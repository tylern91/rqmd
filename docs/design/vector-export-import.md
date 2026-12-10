# Export and import embedding vectors keyed by content hash

Status: Proposed

This note designs `rqmd vectors export` and `rqmd vectors import`, which let several machines that index the same documents share one embedding pass. It changes no code. Every citation below is `path:line` against the tree this note was written in.

## Background: what the index already keys on

Vectors are stored per chunk in `content_vectors`, keyed by `(hash, seq)` where `hash` is the SHA-256 of the indexed text, not a path (`crates/rqmd-core/src/db.rs:138-148`, `crates/rqmd-core/src/db.rs:284`). Each row also carries `chunk_hash` and `vector_key` (`crates/rqmd-core/src/db.rs:227`, `crates/rqmd-core/src/db.rs:234`). The vector itself lives only in the usearch file, keyed by `vid` (`crates/rqmd-core/src/hnsw.rs:3-5`), which is a private field of `Store` (`crates/rqmd-core/src/store.rs:125`), so both subcommands need new `Store` methods; nothing outside `rqmd-core` can read or add vectors today.

Two identities matter and they cover different inputs. `embed_fingerprint` hashes the model name, chunk size, overlap, chunk strategy version, both prompt prefixes and an AST marker per language (`crates/rqmd-core/src/store.rs:2704-2726`); it decides whether `rqmd embed` skips a hash (`crates/rqmd-core/src/db.rs:914-972`, `crates/rqmd-core/src/db.rs:979-987`). `vector_key` hashes backend kind, model, context size, passage prefix and chunk text hash (`crates/rqmd-core/src/store.rs:2654-2660`); it decides whether a chunk's vector can be copied instead of encoded (`crates/rqmd-core/src/store.rs:581-617`, `crates/rqmd-core/src/db.rs:1150-1167`). The fingerprint does not include backend kind or context size, and the key does not include the chunking constants, so import has to check both.

There is more than one current fingerprint: the base one plus one per compiled-in AST language (`crates/rqmd-core/src/store.rs:2799-2807`), and `warn_if_fingerprint_stale` tests set membership, not equality (`crates/rqmd-cli/src/store.rs:207-213`). A single header fingerprint, as the issue sketches, cannot describe a bundle that holds both markdown and source files.

## 1. Bundle format

Choice: a standalone SQLite database file, written by rusqlite, which every rqmd crate that would touch it already links (`crates/rqmd-core/Cargo.toml:60`, bundled SQLite). It has two tables. `bundle_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)` holds the header (section 3). `vectors(hash TEXT NOT NULL, seq INTEGER NOT NULL, pos INTEGER NOT NULL, total_chunks INTEGER NOT NULL, embed_fingerprint TEXT NOT NULL, chunk_hash TEXT NOT NULL, vector_key TEXT NOT NULL, vector BLOB NOT NULL, PRIMARY KEY (hash, seq)) WITHOUT ROWID` holds one row per chunk; `vector` is `dim` little-endian f32 values. Export writes to a temporary file beside the target and renames it into place, so a reader never sees a half-written bundle. Import opens the bundle as its own read-only connection and never ATTACHes it to `index.sqlite`, so nothing in the bundle can name or modify an index table; it runs `PRAGMA quick_check` and checks the exact table and column set before reading a row.

Rejected alternative: a custom versioned binary stream. It would need its own framing, length checks, endianness rule, version dispatch and a hand-written parser for untrusted input, all of which SQLite already provides with typed columns and a primary key that rejects duplicate `(hash, seq)` rows for free. It would be somewhat smaller and could be streamed through a pipe; neither matters enough to justify a new parser. The cost of the SQLite choice is that the importer parses an untrusted database file with the SQLite library; the read-only, never-attached connection and `quick_check` bound that risk but do not remove it.

## 2. Compression

Choice: none. A vector is 768 f32 values (`crates/rqmd-llm/src/lib.rs:106`), 3072 bytes, and that dominates every row. No rqmd crate declares a zstd dependency (zstd appears only as a transitive entry at `Cargo.lock:5419`), and SQLite needs a seekable file, so a user who wants compression can compress the bundle for transport and decompress it before `import`.

Rejected alternative: optional zstd inside the format. It adds a direct dependency and a second code path to test for a saving that is unmeasured; float embeddings are high-entropy, so I expect a small ratio (judgment, see Open questions). If a measurement shows a large saving, compression can be added as a new `format_version` without breaking version 1 readers' error path.

## 3. Header contents and how identity is checked

Choice: `bundle_meta` holds `format` (`rqmd-vectors`), `format_version` (`1`), `dim`, `metric` (`cos`) and `scalar` (`f32`) as the usearch index is built with them (`crates/rqmd-core/src/hnsw.rs:28-35`), `backend_kind`, `model`, `context_size`, `query_prefix`, `passage_prefix`, `fingerprints` (a JSON array of every distinct `embed_fingerprint` in `vectors`), `row_count`, and the exporting rqmd version for diagnostics only. The fingerprint is per row; the header lists the set so a mismatch is reported before any row is read.

Import checks, in this order, and stops at the first failure: format name and version; `dim` equals `EMBED_DIM` and every blob is exactly `dim * 4` bytes; metric and scalar; `backend_kind`, `model` and `context_size` equal the local backend's (`crates/rqmd-core/src/store.rs:620-627`); prefixes equal the compiled constants (`crates/rqmd-llm/src/lib.rs:118-121`); every header fingerprint is in `expected_fingerprint_set()` and every row's fingerprint is in the header list; every row's `vector_key` equals the key recomputed locally from its `chunk_hash` with the local backend; and every hash has rows `0..total_chunks` with one agreed `total_chunks`. Then, for each hash that is indexed locally, import re-chunks the local text with the path of an active document whose fingerprint matches the row's (the same `chunk_document_for_path` call embed makes, `crates/rqmd-core/src/store.rs:538-540`) and requires the chunk count and every `chunk_hash` to match. Chunking needs no model, so this costs CPU only, and it catches a bundle whose fingerprint is right but whose chunks are not.

Rejected alternative: trust the header fingerprint alone, as the issue sketches. It misses backend kind and context size, which change the vector but not the fingerprint: the llama backend reports `llama` and 2048 (`crates/rqmd-llm/src/lib.rs:1324-1330`, `crates/rqmd-llm/src/lib.rs:113`) and the ORT backend reports `ort` and its `max_seq_len`, default 512 (`crates/rqmd-llm/src/ort_backend.rs:353-359`, `crates/rqmd-llm/src/ort_backend.rs:86`). Importing an ORT vector into a llama index with the same model name would pass a fingerprint-only check and silently mix embeddings.

Cost: the local backend kind and context size come from the trait, whose defaults are `unspecified` and `0` (`crates/rqmd-llm/src/lib.rs:278-285`), and `open_store_no_backend` uses a no-op backend (`crates/rqmd-cli/src/store.rs:106-108`). Import must therefore construct the configured backend (`crates/rqmd-cli/src/store.rs:112-114`), which may download models on first run, unless the implementation adds a no-load identity helper alongside `BackendKind::default_embed_model_name` (`crates/rqmd-llm/src/lib.rs:1447-1459`). I recommend the helper; see Open questions.

## 4. Failure behaviour on a mismatch

Choice: every check in section 3 runs before the first HNSW add or SQL write, so a mismatch leaves the index byte-for-byte unchanged. The command exits non-zero and names both values, for example: `rqmd: bundle format version 2 is not supported (this rqmd reads version 1); nothing imported`, `rqmd: bundle dimension 1024 does not match this index (768); nothing imported`, `rqmd: bundle embed fingerprint 'a1b2c3' is not current here (expected one of: 'd4e5f6', '0718aa'); nothing imported`, and the same shape for backend kind, model, context size and prefixes. A vector_key or re-chunk mismatch names the hash and seq and the two values. Interrupting the write phase leaves the same state an interrupted `rqmd embed` leaves, because import reuses its checkpoint order (section 6).

Rejected alternative: import the rows that pass and skip the rest. A bundle whose identity disagrees with the index on any row was produced under a different configuration, so the rows that happen to pass are not trustworthy either; partial import also makes "no rows written" untestable.

## 5. Hashes not in the local content table

Choice: skip them and print the count (`skipped N chunk(s) for M document(s) not indexed here`). Only hashes with an active document and non-empty content are imported. Hashes that already satisfy `hash_needs_embed_excluding` (`crates/rqmd-core/src/db.rs:926-938`) are skipped too and counted as already embedded.

Rejected alternative: hold vectors for unknown hashes until the document is indexed. The orphan predicate treats any `content_vectors` hash with no active document as orphaned (`crates/rqmd-core/src/db.rs:1650-1652`), and every `rqmd embed` and `rqmd update` sweeps those rows and evicts their vectors (`crates/rqmd-cli/src/commands/index.rs:801`, `crates/rqmd-cli/src/commands/index.rs:1051`). Held rows would vanish on the next run. A separate staging table would survive the sweep but needs its own eviction, size bound and doctor reporting; the user can get the same result by running `rqmd update` before `import`.

## 6. Interaction with an existing index (merge, never overwrite)

Choice: import merges per hash, all or nothing. For a hash that has no vectors it adds every chunk. For a hash whose vectors are all stale it supersedes them exactly as embed does: capture the old vids, evict them from HNSW, and delete their rows in the same transaction that inserts the new ones (`crates/rqmd-cli/src/commands/index.rs:491-494`, `crates/rqmd-cli/src/commands/index.rs:307-356`). A hash already embedded at a current fingerprint is never touched. Import never upserts over a live `(hash, seq)`, because `upsert_vector_meta`'s conflict clause replaces `vid` and strands the old HNSW entry (`crates/rqmd-core/src/db.rs:1112-1123`, the drift `crates/rqmd-cli/src/commands/index.rs:712-716` guards against).

The bundle carries no vids. Import allocates each vid locally with `VectorIndex::add` (`crates/rqmd-core/src/hnsw.rs:166-194`), holds `IndexLock` for the whole command as embed does (`crates/rqmd-cli/src/commands/index.rs:573`), and commits through the same sequence: `flush()`, one transaction with the rows plus `set_vector_identity`, and `persist_next_vid_floor` (`crates/rqmd-cli/src/commands/index.rs:315-356`, `crates/rqmd-core/src/db.rs:1839-1848`). Rows get `model` from the header and `embedded_at` set to the import time.

Rejected alternative: refuse any bundle when the local index already has vectors. That forbids the main use, topping up a machine that embedded part of the corpus, and gains nothing because the per-hash rule above already prevents overwrites.

## 7. HNSW cost

Choice: no rebuild. Each imported vector is one incremental usearch insert into the loaded graph; the writer opens the file with a full load, not a view, so peak memory is the whole index (`crates/rqmd-core/src/store.rs:247-252`), and each `flush()` rewrites the whole usearch file through `save_atomic` (`crates/rqmd-core/src/store.rs:685-694`, `crates/rqmd-core/src/hnsw.rs:118`). Embed checkpoints every 50 documents (`crates/rqmd-cli/src/commands/index.rs:360`); import encodes nothing, so a rewrite per 50 hashes would dominate its runtime on a large index. I recommend checkpointing per fixed batch of vectors, sized by measurement, plus once at the end. Insert cost and the right batch size are unmeasured. A resident MCP reader picks up the new file through `reload_if_stale` (`crates/rqmd-core/src/store.rs:325`).

Rejected alternative: rebuild the HNSW file from scratch after import. It costs a re-insert of every vector already present, not only the imported ones, for no gain in correctness.

## 8. What enters the bundle (no paths, no collection definitions)

Choice: export reads exactly two sources. From SQLite it selects `hash, seq, pos, total_chunks, embed_fingerprint, chunk_hash, vector_key, vid` from `content_vectors`, whose full column set is `hash, seq, pos, model, embed_fingerprint, total_chunks, embedded_at, vid` plus `chunk_hash` and `vector_key` (`crates/rqmd-core/src/db.rs:138-148`, `crates/rqmd-core/src/db.rs:227`, `crates/rqmd-core/src/db.rs:234`); none holds a path or a collection name. From usearch it reads each vector by vid (`crates/rqmd-core/src/hnsw.rs:270-280`), and the usearch file stores only vids and vectors (`crates/rqmd-core/src/hnsw.rs:3-5`). The header comes from backend methods and compiled constants. Paths live in `documents.path` and `store_collections.path` (`crates/rqmd-core/src/db.rs:116-127`, `crates/rqmd-core/src/db.rs:150-163`) and contexts in `store_config` (`crates/rqmd-core/src/db.rs:165-168`); export joins `documents` only in a WHERE clause to select which hashes to export (scope below) and never selects a column from it. The implementation's acceptance test checks this on the bytes, not on the code.

Export scope: hashes referenced by an active document, at a fingerprint in the current set, under the configured model; `-c/--collection` narrows that to one collection. Orphaned and stale vectors are never exported. Rows with a NULL `vector_key` or `chunk_hash` (possible until a non-rebuild embed backfills them, `crates/rqmd-cli/src/commands/index.rs:680-682`) make their whole hash skip, with a count and a hint to run `rqmd embed` first; export stays read-only and does not run the backfill itself.

Residual exposure, stated plainly: a content hash lets anyone holding the bundle confirm whether a document they already have is in it, and the vectors encode the meaning of the text. A bundle should be treated as being as sensitive as the documents.

Rejected alternative: export the whole `content_vectors` table and the usearch file as they are. That would carry vids that collide with the importer's allocator, orphaned and stale vectors, and every collection regardless of scope.

## Acceptance-criteria map

- "A design note in docs/ picks the bundle format and answers the questions above": format in section 1, compression in section 2, hashes not yet indexed in section 5, header contents in section 3.
- "The note states the failure behaviour for a fingerprint, dimension or format-version mismatch (error text names both values, no rows written)": section 4, with the ordering guarantee from sections 3 and 6.
- "The note proves, with a read of the code, that no absolute path or collection definition enters the bundle": section 8.
- "An implementation issue is filed with testable acceptance criteria, including embed after import encodes zero chunks": the draft below. This note does not file it.

## Implementation issue draft

Title: Add `rqmd vectors export` and `rqmd vectors import`

Problem: each machine that indexes the same documents embeds them again. Vectors are already keyed by content hash and reusable by `vector_key`, but there is no way to move them between indexes. Build the two subcommands as specified in `docs/design/vector-export-import.md`, as a `Vectors` subcommand group in the style of `Collection` (`crates/rqmd-cli/src/main.rs:158-159`).

Acceptance criteria:

- [ ] AC-1: `rqmd vectors export <file>` writes a SQLite bundle with exactly the `bundle_meta` and `vectors` tables and columns in the design note; the test reads the schema and fails on any extra table or column.
- [ ] AC-2: the bundle's bytes contain neither the fixture collection's absolute directory nor its collection name.
- [ ] AC-3: round trip. Index fixture files on index A, embed, export; index the same files on index B under a different directory and collection name, import, then run embed: embed encodes zero chunks (a recording stub backend like `EncodedLog`, `crates/rqmd-cli/src/commands/index.rs:2618`, records no text), the HNSW size equals the `content_vectors` row count, and a vector search on B returns the imported document. Zero encoded chunks alone is not enough, because embed's fast path returns before it opens a backend (`crates/rqmd-cli/src/commands/index.rs:643-661`).
- [ ] AC-4: a bundle with a different format version, dimension (a hand-built bundle, since `EMBED_DIM` is a compile-time constant), embed fingerprint, backend kind or context size exits non-zero, the error names both values, and the `content_vectors` row count and usearch file are unchanged.
- [ ] AC-5: rows for a hash with no active local document are skipped and counted; no row is written for that hash.
- [ ] AC-6: a hash already embedded at a current fingerprint keeps its vids; a hash with only stale vectors is superseded with no orphaned vids (HNSW size equals row count afterwards).
- [ ] AC-7: a bundle with a missing seq, a `vector_key` that does not recompute, or a `chunk_hash` that does not match local re-chunking is rejected whole.
- [ ] AC-8: import takes `IndexLock` and fails the same way embed does when another writer holds it.
- [ ] AC-9: export skips and counts hashes that have a row with no `vector_key` and does not modify the source index.

## Open questions

- Can import learn the backend kind and context size without loading the model? Today only a constructed backend reports them (section 3). Adding a no-load helper next to `default_embed_model_name` needs a decision on how ORT's configurable `max_seq_len` is resolved without a backend.
- Two machines with the same model name could still load different weights or quantizations; whether `model` (`repo/file`) pins the weights exactly is not verified here. The ORT config records a pinned revision and SHA-256 (`crates/rqmd-llm/src/ort_backend.rs:61-68`), and its own comment says the revision is not part of the embed fingerprint; neither is it part of `vector_key`.
- Vectors from different hardware for the same input may differ in low-order bits. I expect this to be harmless for cosine search, but it is unmeasured.
- The bundle is not signed. A bundle from an untrusted source can claim any vector for a hash it knows, and no check short of re-encoding detects that. Treat import as trusting the exporter.
- Compression ratio on real bundles, HNSW insert time per vector, and the checkpoint batch size (section 7) need measurement before tuning.
- Whether CLI acceptance tests can inject a recording stub backend, or whether AC-3 has to live beside the existing `EncodedLog` tests in `crates/rqmd-cli/src/commands/index.rs`, is for the implementer to settle.
