# Architecture

[← README](../README.md)

## How it works

**Indexing** (`rqmd collection add` / `rqmd update`): each matched file is
read, hashed (SHA-256 of its content — the resulting hash's first 6 hex
characters become the document's `#docid`), and inserted into the BM25 index
immediately. Vector indexing is a separate, deferred step — `rqmd update`
only touches BM25 and bookkeeping, so it stays usable without a model loaded.

**Embedding** (`rqmd embed`): documents that don't have vectors yet (or, with
`--rebuild`, every document) are split into chunks, each chunk is embedded,
and the resulting vectors are added to the HNSW index. A chunk whose text
was already embedded reuses the stored vector instead of being encoded again.
`content_vectors.vector_key` names what a vector was computed from (chunk
text, model, backend kind, context size and passage prefix) and, unlike the
embed fingerprint, ignores the chunking settings, so the same text matches
across documents and across chunker changes. `rqmd embed` fills in the key
for vectors an earlier release stored, from their recorded chunk hash, before
it embeds anything. After an edit, `rqmd update` records the replaced hash in
`documents.prev_hash` and spares its vectors from the orphan sweep until
`rqmd embed` has embedded the new text, then `embed` sweeps them.
`rqmd doctor` can
detect when the chunking parameters or embed model have changed since the
last embed run by comparing a stored fingerprint (below) against the current
configuration — that staleness is what `--rebuild` remedies. `--cleanup` is
a separate, DB-only reclamation path: it sweeps orphaned vectors and content
rows that no document references, without loading a model or touching the
fingerprint.

**Query**: `rqmd search` and `rqmd vsearch` each run a single retrieval mode
directly. `rqmd query` (and the MCP `query` tool) additionally runs LLM-based
query expansion by default — see [Query syntax and expansion](CLI.md#query-syntax-and-expansion)
— fuses every resulting list with RRF, and reranks the fused candidates with
a cross-encoder. As a latency optimization, if the initial BM25 probe on the
raw query already returns a dominant top result (score above a fixed
threshold with a clear gap to the runner-up), expansion is skipped entirely
and the pipeline proceeds directly to reranking that candidate set.

### Query cache

`rqmd query --cache` (off by default; see [Query cache](CLI.md#query-cache)) keeps model output
in `model_cache.sqlite`, a separate SQLite file beside `index.sqlite`, created on the first
cached query with mode `0600` on Unix. It is a separate file rather than a table in the index on
purpose: `index.sqlite` and its schema are never touched, a cache write never contends with an
`update` or `embed` that holds the index lock, and deleting the file is always safe, because the
next query recomputes what it needs. The code is `rqmd_core::model_cache` (storage) and
`crates/rqmd-core/src/store/query_cache.rs` (the three hooks the hybrid query calls).

The file has two tables, `expansion` and `rerank`. Each row has a `key` (a SHA-256 digest), the
`model` and `prompt_version` it was produced under, the value, and a `last_used` counter:

| Table | Key digest covers | Value |
|-------|-------------------|-------|
| `expansion` | the full expansion prompt, which holds the query text, the intent and the template | the generation model's raw output, parsed again on each use |
| `rerank` | the rerank query (intent prepended, as the reranker sees it) and the SHA-256 of the exact chunk text the reranker scored | the score |

A lookup matches only when `model` and `prompt_version` also equal the current ones. `model` is
the model name plus the size and modification time of its weights file, so replacing the weights
under the same name misses; when the weights file cannot be read, that stage neither reads nor
writes the cache. `prompt_version` is a per-table constant plus the rqmd version, so a template
change or an upgrade misses. Keying rerank scores on chunk text means an edited document is
scored again while unchanged notes keep their scores, and a score never depends on which
document or collection the text came from: the reranker scores each (query, chunk) pair on its
own. When only some chunks are cached, the reranker is called for the rest only.

Only real model output is written: an expansion after the generation model returned it, and the
scores of a rerank that ended `Reranked` (see [Rerank fallback](CLI.md#rerank-fallback)). A
failed or skipped expansion, a rerank that failed, ran out of time, was skipped or was
unsupported, and non-finite scores write nothing, so fusion-order fallbacks are never cached.
`rqmd update` does not clear the cache: rows for text that changed are unreachable rather than
wrong. The cache holds at most 10,000 rows across both tables; each write that goes over deletes
the least recently used rows in the same transaction. `rqmd embed --clear-cache` deletes the file;
`rqmd status` reports the row count when the file exists. A cache file that cannot be opened or
read turns the cache off for that run with one stderr line, and lock contention from another
process skips the cache operation silently, so the cache never fails a query. The file holds
query-derived text (the model's expanded queries) and scores; query and chunk text appear only as
digests.

### Full-text tokenization

BM25 runs on Tantivy's default analyzer (split on whitespace and punctuation, drop tokens over
40 bytes, lowercase) with one addition: Han, Hiragana, Katakana and Hangul runs are split into
overlapping bigrams, and a lone CJK character stays a single token. Japanese and Chinese have
no spaces, so without this a sentence was one token — dropped past 40 bytes, and matchable only
as a whole. Now `東京都` finds `私は昨日東京都庁を訪れました`; a query is tokenized the same way,
so it matches as an adjacent-bigram phrase. A single-character query matches only where that
character stands alone, and CJK postings are larger than word-level ones. Latin-script text
tokenizes exactly as before.

The analyzer is part of what the index contains, so `store_config` records the tokenizer version
that built it (`fts_tokenizer_version`). After an upgrade that changes it, a full
`rqmd update` rebuilds the Tantivy index once from the stored document text; `rqmd doctor` and
search warn until then.

### Replacing and removing full-text entries

An entry is stored under its `collection/path`, and the path is a tokenized field, so a lookup by
path is a phrase match: `docs/readme.md` also matches inside `proj/docs/readme.md`. A delete runs
one such lookup, keeps the candidates whose stored path is exactly the one being replaced or
removed (plus entries staged under it in the same batch), and deletes those by their document id.
`update`, `collection remove`, `collection rename` and re-indexing a changed document all go through
this one path. It needs no schema change and no rebuild.

### Smart chunking

Documents longer than the chunk size are split at content-aware break
points rather than at a fixed character offset. The chunker looks for the
highest-scoring break point inside a window centered on the ideal cut
position, scoring candidates by what kind of boundary they are: an H1
heading scores highest, descending through H2–H6, with code-fence
boundaries and horizontal rules scored similarly high, blank lines (paragraph
breaks) lower, list items lower still, and a bare newline as the last
resort. Breaks are never placed inside a fenced code block — if the ideal
cut would land inside one, the search continues past it.

The chunk target is 3,600 characters (roughly 900 tokens at the ~4
characters/token EmbeddingGemma tends toward) with a 540-character (15%)
overlap between consecutive chunks, and the break-point search window
extends 400 characters either side of the ideal cut. Because these figures
are byte offsets into UTF-8 text, and multi-byte characters (accented
letters, em dashes, CJK text) can span two or three bytes each, every
computed cut point is snapped forward or backward to the nearest valid
character boundary before the text is sliced — cutting mid-character would
otherwise corrupt the chunk and panic on decode.

A markdown pipe table (a header row, a `|---|` separator row, then data rows, outside a
code fence) is kept readable across chunk boundaries. Cuts inside a table already fall between
rows, so the chunker only has to repair the continuation: a chunk that begins in a table's data
rows starts at the next whole row and is prefixed with the table's header and separator rows,
so its embedding sees the column names. A header longer than 800 characters is not repeated.
This applies to the markdown chunker only; AST-chunked source files are unaffected.

These three constants (embed model name, chunk size, chunk overlap) feed a
short fingerprint hash that gets stored alongside the index. If any of them
changes — a different embed model, or a future tuning pass on the chunking
parameters — the stored fingerprint no longer matches, and `rqmd doctor`
surfaces that the existing vectors were built under a different
configuration and may need re-embedding.

### AST chunking (source code)

The break-point scoring above is tuned for prose — it has no notion of a
function or class boundary, so source files chunked that way get
near-arbitrary cuts (there's rarely a blank line or heading near the
3,600-character target inside code). Under the default `ast-chunking`
feature, files with a recognized extension are parsed with `tree-sitter`
instead, and chunked at declaration boundaries — function, method, class,
interface, and similar top-level constructs, kept deliberately narrow per
language rather than exhaustive:

| Language | Extensions |
|---|---|
| TypeScript, JavaScript | `.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs` |
| Java, Python | `.java`, `.py` |
| Go, Rust, C# | `.go`, `.rs`, `.cs` |
| Kotlin, Swift | `.kt`, `.kts`, `.swift` |
| HCL (Terraform) | `.tf`, `.tfvars`, `.hcl` (top-level blocks only; a nested block is not a boundary) |
| SQL | `.sql` (one boundary per statement) |
| YAML | `.yaml`, `.yml` (top-level keys and list items only; a nested key is not a boundary) |
| JSON | `.json` (top-level keys only; a nested key is not a boundary) |
| Bash | `.sh`, `.bash` (function definitions only; a nested function is not a boundary) |
| TOML | `.toml` (tables and arrays of tables; keys above the first table form the first chunk) |

For Go, Rust, C#, Kotlin, Swift, HCL, SQL, Bash and TOML, the comments (and, in
Rust, the attributes) on the lines directly above a declaration travel with
it, so a chunk does not end on the doc comment of the next declaration. In
YAML a comment between two keys parses inside the previous key, and in TOML a
comment between two tables parses inside the table above it, so only a comment
above the first TOML table travels forward. Extensions are
matched exactly as written, so `.SQL` is not chunked as SQL. Parsing is capped
at 5 seconds to guard against pathological input; the chunker falls back to the character-offset chunker above whenever
the extension isn't recognized, parsing fails, or the parse yields no
boundary nodes at all (e.g. an empty file). An oversized single function
still gets a reasonable backward-break split via the same windowed-join
primitive the markdown chunker uses, rather than a hard cut mid-token.
Building without the `ast-chunking` feature falls back to the markdown
chunker for every file, source code included. `rqmd status` lists the indexed
extensions that have no grammar.

Languages live in one registry (`crates/rqmd-core/src/ast_chunk.rs`) keyed by
file extension. Adding one takes a table entry (extensions, grammar, boundary
node kinds) and an `ast-<language>` cargo feature with its optional grammar
crate in `crates/rqmd-core/Cargo.toml`, listed in `ast-chunking`; a build can
enable a single language with `--no-default-features --features
rqmd-core/ast-go` instead. Each entry names the text it adds to the embed
fingerprint of its files. The languages chunked before the registry share the
original `ast_chunking:1` marker, so their fingerprints did not change;
every language added since carries its own, so changing one grammar re-embeds
only that language's files. Files of a newly supported language are
re-embedded once, and a chunk whose text is unchanged (every file of up to
3,600 bytes) reuses its stored vector instead of being encoded again.

### Security boundaries

Four boundaries worth knowing before pointing rqmd at content you don't
fully trust:

- **Update-hook trust.** A collection's `update_command` hook only runs
  automatically when its index was reached via an explicit `--index-dir` /
  `RQMD_INDEX_DIR` or the global default. A project-local `.rqmd/` picked up
  implicitly (e.g. by running `rqmd update` inside a cloned repo) skips the
  hook with a warning unless `rqmd update --run-hooks` is passed explicitly
  — see [SECURITY.md](../SECURITY.md#update-hook-trust).
- **Symlink containment.** The collection walker canonicalizes the
  collection root once and excludes any walked entry whose resolved path
  doesn't stay under it — a symlink pointing outside the collection (e.g. at
  `~/.ssh`) is not indexed, even though symlinks that stay inside the root
  are followed normally.
- **MCP result limits.** `search` and `query` clamp a client-supplied
  `limit` to a fixed cap (1000) rather than trusting it unbounded, so a
  malformed or adversarial MCP client request can't force an unbounded
  allocation or a scoped-search overscan past its safety ceiling.
- **MCP refresh.** `refresh: true` on `search` and `query` runs the same
  incremental full-text pass as `rqmd update` (same walk, masks, size cap and
  symlink containment) for the collections the client names, which are only
  matched against the registered collection list and never used as paths. It
  never runs a collection's `update_command`, never embeds, takes the index lock
  for the pass only and skips itself while another process holds it or the
  full-text index awaits its rebuild. The pass lives in `rqmd-cli`
  (`commands/refresh.rs`) and is handed to the server as a callback, because
  `rqmd-mcp` cannot depend on the CLI crate. See
  [Refreshing before a search](MCP.md#refreshing-before-a-search).

---

## Design decisions

| Aspect | Choice |
|--------|--------|
| Search backend | Tantivy (BM25) + usearch (HNSW) |
| Index location | `~/.cache/rqmd/` (Linux) / `~/Library/Caches/rqmd/` (macOS) |
| Embed model | embeddinggemma-300M (GGUF, Metal/CPU) |
| Rerank model | Qwen3-Reranker-0.6B (GGUF) |
| ORT backend | ✓ CoreML / CUDA / DirectML (feature-gated) |
| Query expansion | ✓ LLM-generated lex/vec/hyde (stock Qwen3-1.7B), fused via RRF |
| MlxBackend | Deferred — `mlx-rs` `Array: !Send` conflicts with parallel embed pool |
| Startup time | ~5ms (no JIT) |

The RRF fusion formula, BM25 field weights, chunking parameters (900 tokens /
15% overlap), and docid scheme (`first 6 hex chars of SHA-256(content)`) match
the original qmd design so search quality is preserved.

See [BENCHMARK.md](../BENCHMARK.md) for the de-risking spike results (inference backend
+ DB bake-off) that drove the Tantivy+usearch and llama-cpp-2 decisions.

---

## Score interpretation

Every result carries a single `score` field, but what that number *means*
depends on which stage produced it — and the three stages are not on a
common scale, so comparing a 0.62 from one query to a 0.71 from another
tells you very little on its own.

- **BM25 / FTS score** (`rqmd search`): Tantivy's raw BM25 score is a
  positive, unbounded value where higher is better, but its magnitude isn't
  meaningful in isolation — it depends on term rarity and document length.
  rqmd squashes it into a fixed `[0, 1)` range with the monotonic
  transform `score / (1 + score)`. This preserves ordering exactly (it's
  monotonic) and needs no per-query normalization, but it means a 0.9 from
  one query and a 0.9 from another aren't "equally good" in any absolute
  sense — the transform only makes the *number* boundable, not
  cross-query-comparable.
- **Vector / cosine score** (`rqmd vsearch`): embeddings are unit-normalized,
  so nearest-neighbor search reduces to cosine similarity. The underlying
  index returns a distance where 0 means identical; rqmd reports
  `1 - distance` as the similarity, so 1.0 is a perfect match and scores
  trend toward 0 (or negative, in principle) as vectors diverge.
- **Hybrid / fused score** (`rqmd query`): the default pipeline runs BM25
  and vector search (plus LLM-expanded lex/vec/hyde variants when expansion
  is active) as separate ranked lists, then fuses them with Reciprocal Rank
  Fusion. Each list contributes `weight / (60 + rank + 1)` per document,
  where `rank` is that document's zero-based position within its list
  after collapsing duplicate chunks down to one entry per document. The
  original query's own lists get weight 2.0; expansion-derived lists get
  weight 1.0. Whichever list ranks a document at position 0 anywhere adds a
  flat +0.05 bonus; ranking at position 1 or 2 (without hitting position 0)
  adds +0.02. These bonuses apply unconditionally — they aren't gated on
  how far ahead of the next result a document is — so the fused score is a
  relative ranking signal assembled from several inputs, not a probability
  or confidence value. When reranking runs, the cross-encoder's score for a
  candidate is blended back in as `0.75 * rerank_score + 0.25 * rrf_score`;
  rerank scores themselves are not normalized across pairs, so this blend
  is only meaningful as a way of biasing the RRF ordering, not as an
  absolute quality metric either.

The practical takeaway: use scores to compare results *within* one query's
result set, not across different queries or across `search`/`vsearch`/`query`
modes. Because RRF's OR-semantics mean a document can rank purely from
matching one of several expansion variants, plus the unconditional rank
bonuses above, there's no fixed score threshold below which a result is
"irrelevant" — a low fused score can still be the best available match for
a query with generally weak recall.

---

## Workspace layout

```
rqmd/                    # repo root = Cargo workspace
├── Cargo.toml           # workspace definition + release/dist profiles
├── .cargo/config.toml   # MUSL static build target config
├── crates/
│   ├── rqmd-core/       # engine: search, chunking, store, collections
│   ├── rqmd-llm/        # inference backends (LlamaCpp + ORT)
│   ├── rqmd-cli/        # CLI entry point (clap)
│   └── rqmd-mcp/        # MCP server (rmcp, stdio + HTTP)
├── docs/                # SYNTAX.md, CLI.md, MODELS.md, MCP.md,
│                        # CONFIGURATION.md, ARCHITECTURE.md, CRATE-API.md,
│                        # MIGRATING.md, TROUBLESHOOTING.md, INSTALL.md,
│                        # design/ (proposals that change no code yet)
└── assets/              # rqmd_architecture.svg
```

### Design notes

Proposals that answer a design issue and change no code live in `docs/design/`:

- [vector-export-import.md](design/vector-export-import.md): exporting and importing embedded vectors between indexes.
- [section-embed-rules.md](design/section-embed-rules.md): a per-collection rule to embed only chosen sections, with the measurement bar for building it.
- [mcp-container-image.md](design/mcp-container-image.md): a container image for the MCP server.

### Build profiles

| Profile | Command | LTO | Strip | Use |
|---------|---------|-----|-------|-----|
| `dev` | `cargo build` | off | none | development |
| `release` | `cargo build --release` | thin | debuginfo | testing |
| `dist` | `cargo build --profile dist` | fat | symbols | release binary |
