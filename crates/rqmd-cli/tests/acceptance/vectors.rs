//! `rqmd vectors export` / `rqmd vectors import`. These tests seed vectors
//! through the core store instead of embedding, so they need no model; the
//! round trip that also checks what an embed pass encodes lives beside the
//! other embed tests in `commands/index.rs`.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use predicates::str::contains;
use rusqlite::Connection;
use tempfile::TempDir;

use rqmd_core::store::{chunk_text_hash, expected_embed_fingerprint_for_path, vector_key};
use rqmd_core::{Document, IndexLock, Store, StoreConfig, chunking, db};
use rqmd_llm::{BackendKind, EMBED_DIM, EmbedIdentity};

use super::helpers::rqmd;

fn identity() -> EmbedIdentity {
    BackendKind::Llama.embed_identity()
}

/// A body of `sections` sections, long enough that each fills its own chunk.
fn long_note(tag: &str, sections: usize) -> String {
    (0..sections)
        .map(|n| {
            let filler: String = (0..40)
                .map(|k| format!("{tag} section {n} sentence {k} describes topic {n}-{k}. "))
                .collect();
            format!("# Section {n}\n\n{filler}\n\n")
        })
        .collect()
}

struct Indexed {
    index: TempDir,
    _src: TempDir,
    src_path: PathBuf,
}

/// An index with one collection `name` over `files`, updated and not embedded.
fn indexed(name: &str, files: &[(&str, String)]) -> Indexed {
    let src = TempDir::new().expect("tempdir");
    let src_path = src.path().join(name);
    std::fs::create_dir_all(&src_path).expect("mkdir");
    for (file, body) in files {
        std::fs::write(src_path.join(file), body).expect("write doc");
    }
    let index = TempDir::new().expect("tempdir");
    rqmd(index.path())
        .args(["collection", "add"])
        .arg(&src_path)
        .args(["--name", name])
        .assert()
        .success();
    rqmd(index.path()).arg("update").assert().success();
    Indexed {
        index,
        _src: src,
        src_path,
    }
}

fn open_store(index_dir: &Path) -> Store {
    Store::open(
        StoreConfig {
            db_path: index_dir.join("index.sqlite"),
            tantivy_dir: index_dir.join("tantivy"),
            hnsw_path: index_dir.join("hnsw.usearch"),
            read_only: false,
        },
        rqmd_llm::no_backend(),
    )
    .expect("open store")
}

fn vector_for(chunk_hash: &str) -> Vec<f32> {
    let b = chunk_hash.as_bytes();
    (0..EMBED_DIM)
        .map(|i| (f32::from(b[i % b.len()]) + (i % 7) as f32 + 1.0) / 300.0)
        .collect()
}

/// Give every distinct hash of the documents `keep` accepts the vectors an
/// embed pass would store, at the current fingerprint and with reuse keys.
fn seed(index_dir: &Path, keep: impl Fn(&Document) -> bool) {
    let id = identity();
    let mut s = open_store(index_dir);
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for d in db::list_documents(&s.db, None).expect("documents") {
        if !keep(&d) || !seen.insert(d.hash.clone()) {
            continue;
        }
        let body = db::get_content(&s.db, &d.hash)
            .expect("content")
            .unwrap_or_default();
        let fp = expected_embed_fingerprint_for_path(&id.model, &d.path);
        let chunks = chunking::chunk_document_for_path(&d.path, &body);
        for (seq, c) in chunks.iter().enumerate() {
            let chunk_hash = chunk_text_hash(&c.text);
            let vid = s.add_vector(&vector_for(&chunk_hash)).expect("add vector");
            rows.push((
                d.hash.clone(),
                seq as i64,
                c.pos as i64,
                fp.clone(),
                chunks.len() as i64,
                vid,
                chunk_hash,
            ));
        }
    }
    s.flush().expect("flush");
    let next = s.next_vid();
    let tx = s.db.transaction().expect("tx");
    for (hash, seq, pos, fp, total, vid, chunk_hash) in rows {
        db::upsert_vector_meta(
            &tx,
            &hash,
            seq,
            pos,
            &id.model,
            &fp,
            total,
            vid,
            "2026-01-01T00:00:00Z",
        )
        .expect("meta");
        let key = vector_key(&id.backend_kind, &id.model, id.context_size, &chunk_hash);
        db::set_vector_identity(&tx, &hash, seq, &chunk_hash, &key).expect("identity");
    }
    db::persist_next_vid_floor(&tx, next).expect("floor");
    tx.commit().expect("commit");
}

fn rows_and_hnsw(index_dir: &Path) -> (i64, usize) {
    let rows = Connection::open(index_dir.join("index.sqlite"))
        .expect("open")
        .query_row("SELECT COUNT(*) FROM content_vectors", [], |r| r.get(0))
        .expect("count");
    let s = open_store(index_dir);
    (rows, s.hnsw_size())
}

fn export(a: &Indexed, file: &Path) {
    rqmd(a.index.path())
        .args(["vectors", "export"])
        .arg(file)
        .assert()
        .success();
}

fn two_docs() -> Vec<(&'static str, String)> {
    vec![
        ("one.md", long_note("alpha", 3)),
        ("two.md", long_note("bravo", 3)),
    ]
}

fn bundle_conn(file: &Path) -> Connection {
    Connection::open(file).expect("open bundle")
}

fn edit_bundle(src: &Path, dst: &Path, sql: &str) {
    std::fs::copy(src, dst).expect("copy bundle");
    bundle_conn(dst).execute_batch(sql).expect("edit bundle");
}

/// Import `bundle` into `b`; it must fail, name `needle`, and leave the
/// vector rows and the usearch file as they were.
fn assert_rejected(b: &Indexed, bundle: &Path, needle: &str) {
    let hnsw = b.index.path().join("hnsw.usearch");
    let before = (rows_and_hnsw(b.index.path()), std::fs::read(&hnsw).ok());
    rqmd(b.index.path())
        .args(["vectors", "import"])
        .arg(bundle)
        .assert()
        .failure()
        .stderr(contains(needle));
    let after = (rows_and_hnsw(b.index.path()), std::fs::read(&hnsw).ok());
    assert_eq!(before, after, "a rejected import changes nothing");
}

/// The bundle holds exactly the two tables and the columns the design lists.
#[test]
fn ac_1_export_writes_a_bundle_with_exactly_the_designed_schema() {
    let a = indexed("docs", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);

    let conn = bundle_conn(&file);
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(tables, ["bundle_meta", "vectors"]);
    let cols = |t: &str| -> Vec<(String, String)> {
        conn.prepare(&format!("PRAGMA table_info({t})"))
            .unwrap()
            .query_map([], |r| Ok((r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect()
    };
    assert_eq!(
        cols("bundle_meta"),
        pairs(&[("key", "TEXT"), ("value", "TEXT")])
    );
    assert_eq!(
        cols("vectors"),
        pairs(&[
            ("hash", "TEXT"),
            ("seq", "INTEGER"),
            ("pos", "INTEGER"),
            ("total_chunks", "INTEGER"),
            ("embed_fingerprint", "TEXT"),
            ("chunk_hash", "TEXT"),
            ("vector_key", "TEXT"),
            ("vector", "BLOB"),
        ])
    );
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM vectors", [], |r| r.get(0))
        .unwrap();
    assert!(n >= 2, "the bundle holds the seeded chunks, got {n}");
}

/// Neither the collection's directory nor its name is in the bundle's bytes.
#[test]
fn ac_2_the_bundle_names_neither_the_directory_nor_the_collection() {
    let a = indexed("zq-private-collection", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);

    let bytes = std::fs::read(&file).expect("read bundle");
    let has = |needle: &str| bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
    assert!(!has(&a.src_path.to_string_lossy()), "directory leaked");
    assert!(!has("zq-private-collection"), "collection name leaked");
    assert!(!has("one.md"), "file name leaked");
}

/// A bundle from index A, imported into index B (other directory, other
/// collection name), satisfies embed without a model: the fast path reports
/// nothing pending, and the usearch file holds exactly the rows' vectors.
#[test]
fn ac_3_an_imported_bundle_leaves_embed_nothing_to_do() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);

    let b = indexed("beta", &two_docs());
    assert_eq!(rows_and_hnsw(b.index.path()).0, 0);
    rqmd(b.index.path())
        .args(["vectors", "import"])
        .arg(&file)
        .assert()
        .success()
        .stdout(contains("Imported"));

    let (rows, hnsw) = rows_and_hnsw(b.index.path());
    assert!(rows >= 2);
    assert_eq!(hnsw as i64, rows, "HNSW size equals the row count");
    rqmd(b.index.path())
        .arg("embed")
        .assert()
        .success()
        .stdout(contains("All content hashes already have embeddings"));
}

/// A bundle whose header disagrees with this index is refused, naming both
/// values, and nothing changes.
#[test]
fn ac_4_a_header_mismatch_is_refused_and_changes_nothing() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let good = out.path().join("good.sqlite");
    export(&a, &good);

    let b = indexed("beta", &two_docs());
    seed(b.index.path(), |d| d.path.starts_with("one"));
    let cases = [
        (
            "format_version",
            "2",
            "format version 2 is not supported (this rqmd reads version 1)",
        ),
        (
            "dim",
            "1024",
            "dimension 1024 does not match this index (768)",
        ),
        (
            "fingerprints",
            r#"["zzzzzz"]"#,
            "embed fingerprint 'zzzzzz' is not current here",
        ),
        (
            "backend_kind",
            "ort",
            "backend kind 'ort' does not match this index ('llama')",
        ),
        (
            "context_size",
            "512",
            "context size '512' does not match this index ('2048')",
        ),
    ];
    for (key, value, needle) in cases {
        let bad = out.path().join(format!("bad-{key}.sqlite"));
        edit_bundle(
            &good,
            &bad,
            &format!("UPDATE bundle_meta SET value = '{value}' WHERE key = '{key}'"),
        );
        assert_rejected(&b, &bad, needle);
    }
}

/// Rows for a hash no local document has are skipped and counted.
#[test]
fn ac_5_hashes_with_no_local_document_are_skipped_and_counted() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);
    let absent: String = Connection::open(a.index.path().join("index.sqlite"))
        .unwrap()
        .query_row(
            "SELECT hash FROM documents WHERE path LIKE 'two%'",
            [],
            |r| r.get(0),
        )
        .unwrap();

    let b = indexed(
        "beta",
        &[
            ("one.md", long_note("alpha", 3)),
            ("two.md", long_note("other", 3)),
        ],
    );
    rqmd(b.index.path())
        .args(["vectors", "import"])
        .arg(&file)
        .assert()
        .success()
        .stdout(contains("not indexed here"));
    let written: i64 = Connection::open(b.index.path().join("index.sqlite"))
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM content_vectors WHERE hash = ?1",
            [&absent],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(written, 0);
}

/// A current hash keeps its vids; a stale one is superseded without leaving a
/// vid behind in the usearch file.
#[test]
fn ac_6_current_vectors_are_kept_and_stale_ones_superseded() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);

    let b = indexed("beta", &two_docs());
    seed(b.index.path(), |_| true);
    let db_path = b.index.path().join("index.sqlite");
    let vids = |pattern: &str| -> Vec<i64> {
        Connection::open(&db_path)
            .unwrap()
            .prepare(
                "SELECT vid FROM content_vectors WHERE hash IN \
                 (SELECT hash FROM documents WHERE path LIKE ?1) ORDER BY seq",
            )
            .unwrap()
            .query_map([pattern], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE content_vectors SET embed_fingerprint = 'stale0' WHERE hash IN \
             (SELECT hash FROM documents WHERE path LIKE 'two%')",
            [],
        )
        .unwrap();
    let (kept_before, stale_before) = (vids("one%"), vids("two%"));
    assert_eq!(
        rows_and_hnsw(b.index.path()).0 as usize,
        rows_and_hnsw(b.index.path()).1
    );

    rqmd(b.index.path())
        .args(["vectors", "import"])
        .arg(&file)
        .assert()
        .success();

    assert_eq!(vids("one%"), kept_before, "a current hash keeps its vids");
    let stale_after = vids("two%");
    assert_eq!(stale_after.len(), stale_before.len());
    assert!(
        stale_after.iter().all(|v| !stale_before.contains(v)),
        "stale vids replaced"
    );
    let (rows, hnsw) = rows_and_hnsw(b.index.path());
    assert_eq!(rows as usize, hnsw, "no orphaned vid");
    let stale_left: i64 = Connection::open(&db_path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM content_vectors WHERE embed_fingerprint = 'stale0'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stale_left, 0);
}

/// A missing seq, a key that does not recompute and a chunk hash the local
/// text does not produce each reject the whole bundle.
#[test]
fn ac_7_a_malformed_bundle_is_rejected_whole() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let good = out.path().join("good.sqlite");
    export(&a, &good);
    let b = indexed("beta", &two_docs());

    let missing = out.path().join("missing.sqlite");
    edit_bundle(
        &good,
        &missing,
        "DELETE FROM vectors WHERE hash = (SELECT hash FROM vectors WHERE seq = 1 LIMIT 1) AND seq = 0",
    );
    assert_rejected(&b, &missing, "missing seq 0");

    let bad_key = out.path().join("key.sqlite");
    edit_bundle(
        &good,
        &bad_key,
        "UPDATE vectors SET vector_key = 'deadbeef' WHERE hash = (SELECT MIN(hash) FROM vectors) AND seq = 0",
    );
    assert_rejected(&b, &bad_key, "does not match");

    let id = identity();
    let forged = "f".repeat(32);
    let key = vector_key(&id.backend_kind, &id.model, id.context_size, &forged);
    let bad_chunk = out.path().join("chunk.sqlite");
    edit_bundle(
        &good,
        &bad_chunk,
        &format!(
            "UPDATE vectors SET chunk_hash = '{forged}', vector_key = '{key}' \
             WHERE hash = (SELECT MIN(hash) FROM vectors) AND seq = 0"
        ),
    );
    assert_rejected(&b, &bad_chunk, "from the local text");
    assert_eq!(rows_and_hnsw(b.index.path()).0, 0);
}

/// Import fails the way embed does when another writer holds the index lock.
#[test]
fn ac_8_import_fails_while_another_writer_holds_the_lock() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    export(&a, &file);

    let b = indexed("beta", &two_docs());
    let _lock = IndexLock::acquire(b.index.path()).expect("take the lock");
    let embed = rqmd(b.index.path()).arg("embed").assert().failure();
    let busy = String::from_utf8_lossy(&embed.get_output().stderr).to_string();
    let busy_line = busy.lines().next().expect("embed error line").to_string();
    rqmd(b.index.path())
        .args(["vectors", "import"])
        .arg(&file)
        .assert()
        .failure()
        .stderr(contains(busy_line));
    assert_eq!(rows_and_hnsw(b.index.path()).0, 0);
}

/// A hash with an unkeyed row is skipped and counted, and export reads the
/// source index without changing it.
#[test]
fn ac_9_export_skips_unkeyed_hashes_and_leaves_the_index_alone() {
    let a = indexed("alpha", &two_docs());
    seed(a.index.path(), |_| true);
    let db_path = a.index.path().join("index.sqlite");
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE content_vectors SET vector_key = NULL WHERE hash IN \
             (SELECT hash FROM documents WHERE path LIKE 'two%')",
            [],
        )
        .unwrap();
    let hnsw = a.index.path().join("hnsw.usearch");
    let before = (rows_and_hnsw(a.index.path()), std::fs::read(&hnsw).unwrap());
    let dump = |p: &Path| -> Vec<(String, i64, Option<String>, i64)> {
        Connection::open(p)
            .unwrap()
            .prepare("SELECT hash, seq, vector_key, vid FROM content_vectors ORDER BY hash, seq")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let rows_before = dump(&db_path);

    let out = TempDir::new().expect("tempdir");
    let file = out.path().join("bundle.sqlite");
    rqmd(a.index.path())
        .args(["vectors", "export"])
        .arg(&file)
        .assert()
        .success()
        .stderr(contains(
            "skipped 1 hash(es) whose vectors have no reuse key",
        ));

    let hashes: i64 = bundle_conn(&file)
        .query_row("SELECT COUNT(DISTINCT hash) FROM vectors", [], |r| r.get(0))
        .unwrap();
    assert_eq!(hashes, 1);
    assert_eq!(dump(&db_path), rows_before);
    assert_eq!(
        (rows_and_hnsw(a.index.path()), std::fs::read(&hnsw).unwrap()),
        before
    );
}
