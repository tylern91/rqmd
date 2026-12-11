//! `rqmd vectors export` and `rqmd vectors import`: move embeddings between
//! indexes that hold the same documents, keyed by content hash.
//!
//! The bundle is a standalone SQLite file with a `bundle_meta` header table and
//! a `vectors` table. It carries no path, collection name or vid. Import checks
//! the whole bundle before it writes the first vector, so a mismatch leaves the
//! index untouched.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rqmd_core::embed_exclusion::{self, EmbedExclusions};
use rqmd_core::store::{
    chunk_text_hash, expected_embed_ast_fingerprints, expected_embed_fingerprint,
    expected_embed_fingerprint_for_path, rfc3339_now, vector_key,
};
use rqmd_core::{Document, IndexLock, PendingVectorMeta, chunking, db};
use rqmd_llm::{
    BackendKind, EMBED_DIM, EMBEDDINGGEMMA_PASSAGE_PREFIX, EMBEDDINGGEMMA_QUERY_PREFIX,
    EmbedIdentity,
};

use crate::commands::index::checkpoint;
use crate::{format as fmt, store};

const FORMAT_NAME: &str = "rqmd-vectors";
const FORMAT_VERSION: u32 = 1;
const METRIC: &str = "cos";
const SCALAR: &str = "f32";

/// Vectors written between two checkpoints. Each checkpoint rewrites the whole
/// usearch file, so this is far coarser than embed's per-50-documents cadence:
/// import encodes nothing and would otherwise spend its time saving.
const IMPORT_CHECKPOINT_VECTORS: usize = 5000;

const META_TABLE_COLUMNS: [(&str, &str); 2] = [("key", "TEXT"), ("value", "TEXT")];
const VECTORS_TABLE_COLUMNS: [(&str, &str); 8] = [
    ("hash", "TEXT"),
    ("seq", "INTEGER"),
    ("pos", "INTEGER"),
    ("total_chunks", "INTEGER"),
    ("embed_fingerprint", "TEXT"),
    ("chunk_hash", "TEXT"),
    ("vector_key", "TEXT"),
    ("vector", "BLOB"),
];

const BUNDLE_SCHEMA: &str = "
CREATE TABLE bundle_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE vectors(
    hash TEXT NOT NULL,
    seq INTEGER NOT NULL,
    pos INTEGER NOT NULL,
    total_chunks INTEGER NOT NULL,
    embed_fingerprint TEXT NOT NULL,
    chunk_hash TEXT NOT NULL,
    vector_key TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (hash, seq)
) WITHOUT ROWID;
";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub hashes: usize,
    pub chunks: usize,
    /// Hashes with a row that has no `vector_key` or `chunk_hash`.
    pub skipped_unkeyed: usize,
    /// Hashes whose vectors are stale, partial, from another backend, or
    /// missing from the usearch file.
    pub skipped_unusable: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub hashes: usize,
    pub chunks: usize,
    /// Hashes that already have vectors at a current fingerprint.
    pub already_hashes: usize,
    pub already_chunks: usize,
    /// Hashes with no active local document that can be embedded.
    pub skipped_hashes: usize,
    pub skipped_chunks: usize,
}

pub fn run_export(index_dir: &Path, file: &Path, collection: Option<&str>) -> Result<()> {
    let identity = BackendKind::from_env().embed_identity();
    let summary = export_bundle(index_dir, file, collection, &identity)?;
    println!(
        "Exported {} chunk(s) from {} document hash(es) to {}",
        summary.chunks,
        summary.hashes,
        file.display()
    );
    if summary.skipped_unkeyed > 0 {
        eprintln!(
            "{}",
            fmt::Paint::stderr().yellow(format!(
                "rqmd: skipped {} hash(es) whose vectors have no reuse key; run `rqmd embed` first",
                summary.skipped_unkeyed
            ))
        );
    }
    if summary.skipped_unusable > 0 {
        eprintln!(
            "{}",
            fmt::Paint::stderr().yellow(format!(
                "rqmd: skipped {} hash(es) whose vectors are stale, partial or from another backend",
                summary.skipped_unusable
            ))
        );
    }
    Ok(())
}

pub fn run_import(index_dir: &Path, file: &Path) -> Result<()> {
    let identity = BackendKind::from_env().embed_identity();
    let s = import_bundle(index_dir, file, &identity)?;
    println!(
        "Imported {} chunk(s) for {} document hash(es)",
        s.chunks, s.hashes
    );
    if s.already_hashes > 0 {
        println!(
            "skipped {} chunk(s) for {} document(s) already embedded here",
            s.already_chunks, s.already_hashes
        );
    }
    if s.skipped_hashes > 0 {
        println!(
            "skipped {} chunk(s) for {} document(s) not indexed here",
            s.skipped_chunks, s.skipped_hashes
        );
    }
    Ok(())
}

/// The fingerprints that are current for `model`: the base one and one per
/// compiled-in AST language.
fn current_fingerprints(model: &str) -> Vec<String> {
    std::iter::once(expected_embed_fingerprint(model))
        .chain(
            expected_embed_ast_fingerprints(model)
                .into_iter()
                .map(|g| g.fingerprint),
        )
        .collect()
}

// ── Export ───────────────────────────────────────────────────────────────────

struct ExportRow {
    seq: i64,
    pos: i64,
    total_chunks: i64,
    fingerprint: String,
    chunk_hash: String,
    vector_key: String,
    vector: Vec<f32>,
}

enum HashExport {
    Rows(Vec<ExportRow>),
    Unkeyed,
    Unusable,
}

/// Write the current vectors of the active documents (of `collection`, when
/// given) to a new bundle at `out`. Reads two things only: `content_vectors`
/// and the usearch file; `documents` is consulted to choose hashes and never
/// selected from, so no path or collection name can reach the bundle.
pub fn export_bundle(
    index_dir: &Path,
    out: &Path,
    collection: Option<&str>,
    identity: &EmbedIdentity,
) -> Result<ExportSummary> {
    store::require_index(index_dir)?;
    if out.exists() {
        bail!("{} already exists; choose a new file name", out.display());
    }
    let s = store::open_store_no_backend(index_dir, true)?;
    if let Some(c) = collection
        && !db::list_collections(&s.db)?.iter().any(|col| col.name == c)
    {
        bail!("collection '{c}' not found");
    }
    let hashes: BTreeSet<String> = db::list_documents(&s.db, collection)?
        .into_iter()
        .map(|d| d.hash)
        .collect();
    let current: HashSet<String> = current_fingerprints(&identity.model).into_iter().collect();

    let mut summary = ExportSummary::default();
    let mut exported: Vec<(String, Vec<ExportRow>)> = Vec::new();
    for hash in hashes {
        match export_rows(&s, &hash, identity, &current)? {
            None => {}
            Some(HashExport::Unkeyed) => summary.skipped_unkeyed += 1,
            Some(HashExport::Unusable) => summary.skipped_unusable += 1,
            Some(HashExport::Rows(rows)) => {
                summary.hashes += 1;
                summary.chunks += rows.len();
                exported.push((hash, rows));
            }
        }
    }
    write_bundle(out, identity, &exported)?;
    Ok(summary)
}

/// `None` when the hash has no vector rows at all.
fn export_rows(
    s: &rqmd_core::Store,
    hash: &str,
    identity: &EmbedIdentity,
    current: &HashSet<String>,
) -> Result<Option<HashExport>> {
    type Raw = (
        i64,
        i64,
        i64,
        String,
        String,
        Option<String>,
        Option<String>,
        i64,
    );
    let mut stmt = s.db.prepare(
        "SELECT seq, pos, total_chunks, embed_fingerprint, model, chunk_hash, vector_key, vid \
         FROM content_vectors WHERE hash = ?1 ORDER BY seq",
    )?;
    let raw: Vec<Raw> = stmt
        .query_map(params![hash], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.iter().any(|r| r.5.is_none() || r.6.is_none()) {
        return Ok(Some(HashExport::Unkeyed));
    }
    let complete = raw
        .iter()
        .enumerate()
        .all(|(i, r)| r.0 == i as i64 && r.2 == raw.len() as i64);
    let mut rows = Vec::with_capacity(raw.len());
    for (seq, pos, total_chunks, fingerprint, model, chunk_hash, key, vid) in raw {
        let (chunk_hash, key) = (chunk_hash.unwrap_or_default(), key.unwrap_or_default());
        let recomputed = vector_key(
            &identity.backend_kind,
            &identity.model,
            identity.context_size,
            &chunk_hash,
        );
        if !complete
            || model != identity.model
            || !current.contains(&fingerprint)
            || recomputed != key
        {
            return Ok(Some(HashExport::Unusable));
        }
        let Ok(vector) = s.vector_for_vid(vid as u64) else {
            return Ok(Some(HashExport::Unusable));
        };
        rows.push(ExportRow {
            seq,
            pos,
            total_chunks,
            fingerprint,
            chunk_hash,
            vector_key: key,
            vector,
        });
    }
    Ok(Some(HashExport::Rows(rows)))
}

fn write_bundle(
    out: &Path,
    identity: &EmbedIdentity,
    exported: &[(String, Vec<ExportRow>)],
) -> Result<()> {
    let dir = out.parent().filter(|p| !p.as_os_str().is_empty());
    let tmp = tmp_path(out);
    let result = (|| -> Result<()> {
        let mut conn =
            Connection::open(&tmp).with_context(|| format!("create bundle {}", tmp.display()))?;
        conn.execute_batch(BUNDLE_SCHEMA)?;
        let tx = conn.transaction()?;
        let fingerprints: BTreeSet<&str> = exported
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|r| r.fingerprint.as_str()))
            .collect();
        let row_count: usize = exported.iter().map(|(_, rows)| rows.len()).sum();
        let meta: [(&str, String); 13] = [
            ("format", FORMAT_NAME.to_string()),
            ("format_version", FORMAT_VERSION.to_string()),
            ("dim", EMBED_DIM.to_string()),
            ("metric", METRIC.to_string()),
            ("scalar", SCALAR.to_string()),
            ("backend_kind", identity.backend_kind.clone()),
            ("model", identity.model.clone()),
            ("context_size", identity.context_size.to_string()),
            ("query_prefix", EMBEDDINGGEMMA_QUERY_PREFIX.to_string()),
            ("passage_prefix", EMBEDDINGGEMMA_PASSAGE_PREFIX.to_string()),
            (
                "fingerprints",
                serde_json::to_string(&fingerprints.into_iter().collect::<Vec<_>>())?,
            ),
            ("row_count", row_count.to_string()),
            ("rqmd_version", env!("CARGO_PKG_VERSION").to_string()),
        ];
        for (k, v) in meta {
            tx.execute(
                "INSERT INTO bundle_meta(key, value) VALUES (?1, ?2)",
                params![k, v],
            )?;
        }
        {
            let mut ins = tx.prepare(
                "INSERT INTO vectors(hash, seq, pos, total_chunks, embed_fingerprint, \
                 chunk_hash, vector_key, vector) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (hash, rows) in exported {
                for r in rows {
                    let blob: Vec<u8> = r.vector.iter().flat_map(|f| f.to_le_bytes()).collect();
                    ins.execute(params![
                        hash,
                        r.seq,
                        r.pos,
                        r.total_chunks,
                        r.fingerprint,
                        r.chunk_hash,
                        r.vector_key,
                        blob
                    ])?;
                }
            }
        }
        tx.commit()?;
        drop(conn);
        if let Some(d) = dir {
            std::fs::create_dir_all(d).ok();
        }
        std::fs::rename(&tmp, out)
            .with_context(|| format!("move bundle into place at {}", out.display()))
    })();
    if result.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

fn tmp_path(out: &Path) -> PathBuf {
    let mut name = out.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}", std::process::id()));
    out.with_file_name(name)
}

// ── Import ───────────────────────────────────────────────────────────────────

struct BundleRow {
    seq: i64,
    pos: i64,
    chunk_hash: String,
}

/// One hash of the bundle that passed every check and can be written.
struct ImportPlan {
    hash: String,
    fingerprint: String,
    total_chunks: i64,
    rows: Vec<BundleRow>,
}

fn open_bundle(file: &Path) -> Result<Connection> {
    if !file.is_file() {
        bail!("bundle {} not found", file.display());
    }
    let conn = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("open bundle {}", file.display()))?;
    let not_a_bundle = |detail: String| {
        anyhow::anyhow!(
            "{} is not a vectors bundle ({detail}); nothing imported",
            file.display()
        )
    };
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| not_a_bundle(e.to_string()))?;
    if check != "ok" {
        return Err(not_a_bundle(format!("integrity check: {check}")));
    }
    let objects: BTreeSet<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")
        .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| not_a_bundle(e.to_string()))?;
    let expected: BTreeSet<String> = ["bundle_meta", "vectors"].map(String::from).into();
    if objects != expected {
        return Err(not_a_bundle(format!("found {objects:?}")));
    }
    for (table, want) in [
        ("bundle_meta", &META_TABLE_COLUMNS[..]),
        ("vectors", &VECTORS_TABLE_COLUMNS[..]),
    ] {
        let got: Vec<(String, String)> = conn
            .prepare(&format!("PRAGMA table_info({table})"))?
            .query_map([], |r| {
                Ok((r.get(1)?, r.get::<_, String>(2)?.to_uppercase()))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let want: Vec<(String, String)> = want
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect();
        if got != want {
            return Err(not_a_bundle(format!("table {table} has columns {got:?}")));
        }
    }
    Ok(conn)
}

fn read_meta(conn: &Connection) -> Result<HashMap<String, String>> {
    Ok(conn
        .prepare("SELECT key, value FROM bundle_meta")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn meta<'a>(m: &'a HashMap<String, String>, key: &str) -> Result<&'a str> {
    m.get(key)
        .map(String::as_str)
        .with_context(|| format!("bundle header has no '{key}'; nothing imported"))
}

fn expect_equal(what: &str, bundle: &str, local: &str) -> Result<()> {
    if bundle != local {
        bail!("bundle {what} '{bundle}' does not match this index ('{local}'); nothing imported");
    }
    Ok(())
}

/// Header checks, in the order the design lists them. Returns the fingerprints
/// the header declares.
fn check_header(m: &HashMap<String, String>, identity: &EmbedIdentity) -> Result<Vec<String>> {
    let format = meta(m, "format")?;
    if format != FORMAT_NAME {
        bail!("bundle format '{format}' is not '{FORMAT_NAME}'; nothing imported");
    }
    let version = meta(m, "format_version")?;
    if version != FORMAT_VERSION.to_string() {
        bail!(
            "bundle format version {version} is not supported (this rqmd reads version \
             {FORMAT_VERSION}); nothing imported"
        );
    }
    let dim = meta(m, "dim")?;
    if dim != EMBED_DIM.to_string() {
        bail!("bundle dimension {dim} does not match this index ({EMBED_DIM}); nothing imported");
    }
    expect_equal("metric", meta(m, "metric")?, METRIC)?;
    expect_equal("scalar type", meta(m, "scalar")?, SCALAR)?;
    expect_equal(
        "backend kind",
        meta(m, "backend_kind")?,
        &identity.backend_kind,
    )?;
    expect_equal("model", meta(m, "model")?, &identity.model)?;
    expect_equal(
        "context size",
        meta(m, "context_size")?,
        &identity.context_size.to_string(),
    )?;
    expect_equal(
        "query prefix",
        meta(m, "query_prefix")?,
        EMBEDDINGGEMMA_QUERY_PREFIX,
    )?;
    expect_equal(
        "passage prefix",
        meta(m, "passage_prefix")?,
        EMBEDDINGGEMMA_PASSAGE_PREFIX,
    )?;
    let declared: Vec<String> = serde_json::from_str(meta(m, "fingerprints")?)
        .context("bundle header 'fingerprints' is not a JSON array of strings")?;
    let current = current_fingerprints(&identity.model);
    for fp in &declared {
        if !current.contains(fp) {
            let expected = current
                .iter()
                .map(|f| format!("'{f}'"))
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "bundle embed fingerprint '{fp}' is not current here (expected one of: \
                 {expected}); nothing imported"
            );
        }
    }
    Ok(declared)
}

struct RawRow {
    hash: String,
    seq: i64,
    pos: i64,
    total_chunks: i64,
    fingerprint: String,
    chunk_hash: String,
    vector_key: String,
    blob_len: i64,
}

/// Reject a vector no backend could have produced, so a damaged or crafted
/// bundle cannot put NaN, infinite or all-zero vectors into the HNSW index,
/// where they break cosine distance for every query.
/// Real embeddings sit near unit length; this range only excludes vectors
/// whose norm underflows or overflows f32 distance arithmetic.
const SQUARED_NORM_RANGE: std::ops::RangeInclusive<f64> = 1e-6..=1e6;

fn check_vector(v: &[f32]) -> std::result::Result<(), String> {
    if let Some(x) = v.iter().find(|x| !x.is_finite()) {
        return Err(format!("holds a non-finite value ({x})"));
    }
    let squared: f64 = v.iter().map(|&x| f64::from(x).powi(2)).sum();
    if !SQUARED_NORM_RANGE.contains(&squared) {
        return Err(format!(
            "has squared norm {squared}, outside {SQUARED_NORM_RANGE:?}"
        ));
    }
    Ok(())
}

/// Check every vector's values before the first write.
fn check_vector_values(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT hash, seq, vector FROM vectors")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let blob: Vec<u8> = row.get(2)?;
        let vector: Vec<f32> = blob
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        if let Err(why) = check_vector(&vector) {
            let hash: String = row.get(0)?;
            let seq: i64 = row.get(1)?;
            bail!("bundle vector {hash}/{seq} {why}; nothing imported");
        }
    }
    Ok(())
}

/// Group the bundle's rows by hash and check each group's structure and keys.
fn read_groups(
    conn: &Connection,
    declared: &[String],
    identity: &EmbedIdentity,
) -> Result<BTreeMap<String, Vec<RawRow>>> {
    let mut stmt = conn.prepare(
        "SELECT hash, seq, pos, total_chunks, embed_fingerprint, chunk_hash, vector_key, \
         length(vector) FROM vectors ORDER BY hash, seq",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(RawRow {
            hash: r.get(0)?,
            seq: r.get(1)?,
            pos: r.get(2)?,
            total_chunks: r.get(3)?,
            fingerprint: r.get(4)?,
            chunk_hash: r.get(5)?,
            vector_key: r.get(6)?,
            blob_len: r.get(7)?,
        })
    })?;
    let mut groups: BTreeMap<String, Vec<RawRow>> = BTreeMap::new();
    for row in rows {
        let row = row?;
        groups.entry(row.hash.clone()).or_default().push(row);
    }
    for (hash, rows) in &groups {
        for (i, r) in rows.iter().enumerate() {
            if r.seq != i as i64 {
                bail!(
                    "bundle is missing seq {i} of hash {hash} (next row is seq {}); nothing imported",
                    r.seq
                );
            }
            if r.total_chunks != rows[0].total_chunks || r.fingerprint != rows[0].fingerprint {
                bail!(
                    "bundle rows of hash {hash} disagree on chunk count or fingerprint; nothing imported"
                );
            }
            if !declared.contains(&r.fingerprint) {
                bail!(
                    "bundle row {hash}/{} has fingerprint '{}' that its header does not list; \
                     nothing imported",
                    r.seq,
                    r.fingerprint
                );
            }
            if r.blob_len != (EMBED_DIM * 4) as i64 {
                bail!(
                    "bundle vector {hash}/{} is {} byte(s), expected {}; nothing imported",
                    r.seq,
                    r.blob_len,
                    EMBED_DIM * 4
                );
            }
            let want = vector_key(
                &identity.backend_kind,
                &identity.model,
                identity.context_size,
                &r.chunk_hash,
            );
            if r.vector_key != want {
                bail!(
                    "bundle vector_key '{}' of {hash}/{} does not match '{want}' recomputed \
                     here; nothing imported",
                    r.vector_key,
                    r.seq
                );
            }
        }
        if rows[0].total_chunks != rows.len() as i64 {
            bail!(
                "bundle hash {hash} claims {} chunk(s) but has {}; nothing imported",
                rows[0].total_chunks,
                rows.len()
            );
        }
    }
    Ok(groups)
}

/// Re-chunk the local text of `hash` with the path of an active, embeddable
/// document whose fingerprint is the bundle's, and require the same chunks.
/// `Ok(None)` when no such document exists here.
fn check_local_chunks(
    s: &rqmd_core::Store,
    docs: &[&Document],
    rows: &[RawRow],
    identity: &EmbedIdentity,
) -> Result<Option<()>> {
    let hash = &rows[0].hash;
    let Some(doc) = docs.iter().find(|d| {
        expected_embed_fingerprint_for_path(&identity.model, &d.path) == rows[0].fingerprint
    }) else {
        return Ok(None);
    };
    let body = db::get_content(&s.db, hash)?.unwrap_or_default();
    if body.is_empty() {
        return Ok(None);
    }
    let chunks = chunking::chunk_document_for_path(&doc.path, &body);
    if chunks.len() != rows.len() {
        bail!(
            "bundle hash {hash} has {} chunk(s) but this rqmd cuts {} from the local text; \
             nothing imported",
            rows.len(),
            chunks.len()
        );
    }
    for (chunk, r) in chunks.iter().zip(rows) {
        let local = chunk_text_hash(&chunk.text);
        if local != r.chunk_hash {
            bail!(
                "bundle chunk_hash '{}' of {hash}/{} does not match '{local}' from the local \
                 text; nothing imported",
                r.chunk_hash,
                r.seq
            );
        }
    }
    Ok(Some(()))
}

/// Merge the bundle's vectors into the index at `index_dir`. Every check runs
/// before the first write.
pub fn import_bundle(
    index_dir: &Path,
    file: &Path,
    identity: &EmbedIdentity,
) -> Result<ImportSummary> {
    store::require_index(index_dir)?;
    let lock = IndexLock::acquire(index_dir)?;
    let bundle = open_bundle(file)?;
    let header = read_meta(&bundle)?;
    let declared = check_header(&header, identity)?;
    let groups = read_groups(&bundle, &declared, identity)?;
    check_vector_values(&bundle)?;
    let declared_rows: usize = meta(&header, "row_count")?.parse().unwrap_or(usize::MAX);
    let actual_rows: usize = groups.values().map(Vec::len).sum();
    if declared_rows != actual_rows {
        bail!(
            "bundle header says {declared_rows} row(s) but holds {actual_rows}; nothing imported"
        );
    }

    let mut s = store::open_store_no_backend(index_dir, false)?;
    let exclusions = EmbedExclusions::load(&s.db)?;
    let excluded = embed_exclusion::excluded_docs(&s.db, &exclusions)?;
    let base_fp = expected_embed_fingerprint(&identity.model);
    let ast_fps = expected_embed_ast_fingerprints(&identity.model);
    let mut docs_by_hash: HashMap<String, Vec<Document>> = HashMap::new();
    for d in db::list_documents(&s.db, None)? {
        if !excluded.ids.contains(&d.id) {
            docs_by_hash.entry(d.hash.clone()).or_default().push(d);
        }
    }

    let mut summary = ImportSummary::default();
    let mut plans: Vec<ImportPlan> = Vec::new();
    for (hash, rows) in &groups {
        let docs: Vec<&Document> = docs_by_hash
            .get(hash)
            .map(|v| v.iter().collect())
            .unwrap_or_default();
        if docs.is_empty() || check_local_chunks(&s, &docs, rows, identity)?.is_none() {
            summary.skipped_hashes += 1;
            summary.skipped_chunks += rows.len();
            continue;
        }
        if !db::hash_needs_embed_excluding(&s.db, hash, &base_fp, &ast_fps, &excluded.ids)? {
            summary.already_hashes += 1;
            summary.already_chunks += rows.len();
            continue;
        }
        plans.push(ImportPlan {
            hash: hash.clone(),
            fingerprint: rows[0].fingerprint.clone(),
            total_chunks: rows[0].total_chunks,
            rows: rows
                .iter()
                .map(|r| BundleRow {
                    seq: r.seq,
                    pos: r.pos,
                    chunk_hash: r.chunk_hash.clone(),
                })
                .collect(),
        });
    }

    write_plans(&mut s, &bundle, &plans, identity, &lock, &mut summary)?;
    Ok(summary)
}

fn write_plans(
    s: &mut rqmd_core::Store,
    bundle: &Connection,
    plans: &[ImportPlan],
    identity: &EmbedIdentity,
    lock: &IndexLock,
    summary: &mut ImportSummary,
) -> Result<()> {
    let now = rfc3339_now();
    let mut pending: Vec<PendingVectorMeta> = Vec::new();
    let mut pending_deletes: HashSet<String> = HashSet::new();
    let mut read =
        bundle.prepare("SELECT vector, vector_key FROM vectors WHERE hash = ?1 AND seq = ?2")?;
    for plan in plans {
        lock.heartbeat();
        // The same supersede-then-insert swap `rqmd embed` performs: capture the
        // old vids, evict them, and drop their rows in the next commit.
        if db::hash_has_any_vector(&s.db, &plan.hash) {
            let stale = db::vids_for_hash(&s.db, &plan.hash)?;
            s.evict_hnsw_vectors(&stale)?;
            pending_deletes.insert(plan.hash.clone());
        }
        for r in &plan.rows {
            let (blob, key): (Vec<u8>, String) = read
                .query_row(params![plan.hash, r.seq], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
            let vector: Vec<f32> = blob
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let vid = s.add_vector(&vector)?;
            pending.push(PendingVectorMeta {
                hash: plan.hash.clone(),
                seq: r.seq,
                pos: r.pos,
                model: identity.model.clone(),
                fingerprint: plan.fingerprint.clone(),
                total_chunks: plan.total_chunks,
                vid,
                now: now.clone(),
                chunk_hash: r.chunk_hash.clone(),
                vector_key: key,
            });
            summary.chunks += 1;
        }
        summary.hashes += 1;
        if pending.len() >= IMPORT_CHECKPOINT_VECTORS {
            checkpoint(s, &mut pending, &mut pending_deletes)?;
        }
    }
    checkpoint(s, &mut pending, &mut pending_deletes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(n: usize) -> Vec<f32> {
        let mut v = vec![0.0; n];
        v[0] = 1.0;
        v
    }

    #[test]
    fn a_finite_nonzero_vector_passes() {
        assert!(check_vector(&unit(EMBED_DIM)).is_ok());
    }

    #[test]
    fn non_finite_zero_and_huge_vectors_are_rejected() {
        let mut nan = unit(EMBED_DIM);
        nan[1] = f32::NAN;
        assert!(check_vector(&nan).unwrap_err().contains("non-finite"));
        let mut inf = unit(EMBED_DIM);
        inf[1] = f32::NEG_INFINITY;
        assert!(check_vector(&inf).unwrap_err().contains("non-finite"));
        assert!(
            check_vector(&vec![0.0; EMBED_DIM])
                .unwrap_err()
                .contains("norm")
        );
        assert!(
            check_vector(&vec![1e30_f32; EMBED_DIM])
                .unwrap_err()
                .contains("norm")
        );
    }
}
