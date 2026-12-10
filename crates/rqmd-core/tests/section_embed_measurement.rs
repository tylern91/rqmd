//! Measures how many chunks a per-collection "embed only these sections" rule would keep on a real
//! collection (the vectors-saved stage of docs/design/section-embed-rules.md).
//!
//! For every distinct active document of one collection it runs the real splitter, finds the
//! sections whose heading starts with one of `PATTERNS`, and counts the chunks that overlap
//! one. A chunk the rule would drop is a vector saved. It only measures: chunking, the embed
//! fingerprint and the index are untouched, and the index is opened read-only.
//!
//! One `#[ignore]` test, run by hand against an index (a copy is safest):
//!
//! ```text
//! RQMD_MEASURE_INDEX=/path/to/index.sqlite RQMD_MEASURE_COLLECTION=<name> \
//!   cargo test -p rqmd-core --test section_embed_measurement -- --ignored --nocapture
//! ```
//!
//! A section runs from its heading to the next heading of the same or a higher level; headings inside
//! fenced code blocks do not count. A chunk counts as inside a section when their byte ranges overlap.
//! Documents are chunked once per content hash. The section finder is plain code with ordinary tests
//! on synthetic strings, so CI covers it without an index.

use anyhow::{Context, Result};
use rqmd_core::chunking::chunk_document_for_path;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Path of the `index.sqlite` to measure (required, no default).
const ENV_INDEX: &str = "RQMD_MEASURE_INDEX";
/// Collection to measure (required, no default).
const ENV_COLLECTION: &str = "RQMD_MEASURE_COLLECTION";

/// Heading prefixes the candidate rule keeps, compared case-insensitively.
const PATTERNS: [&str; 4] = ["summary", "tl;dr", "overview", "key points"];

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    let rest = line.get(level..)?;
    if level == 0 || level > 6 || !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((level, rest.trim()))
}

fn matches_pattern(title: &str) -> bool {
    let title = title.to_lowercase();
    PATTERNS.iter().any(|p| title.starts_with(p))
}

/// Byte ranges of the sections of `doc` whose heading matches a pattern.
fn selected_ranges(doc: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut in_fence = false;
    let mut open: Option<(usize, usize)> = None;
    let mut offset = 0;
    for line in doc.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence && let Some((level, title)) = heading(line.trim_end()) {
            if let Some((open_level, start)) = open
                && level <= open_level
            {
                ranges.push((start, offset));
                open = None;
            }
            if open.is_none() && matches_pattern(title) {
                open = Some((level, offset));
            }
        }
        offset += line.len();
    }
    if let Some((_, start)) = open {
        ranges.push((start, doc.len()));
    }
    ranges
}

fn overlaps(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges.iter().any(|&(s, e)| start < e && s < end)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Tally {
    docs: usize,
    chunks: usize,
    kept: usize,
    docs_without_match: usize,
    docs_shared_with_other_collection: usize,
}

impl Tally {
    fn add_doc(&mut self, chunks: usize, kept: usize, shared: bool) {
        self.docs += 1;
        self.chunks += chunks;
        self.kept += kept;
        self.docs_without_match += usize::from(kept == 0);
        self.docs_shared_with_other_collection += usize::from(shared);
    }
}

fn pct(n: usize, of: usize) -> String {
    if of == 0 {
        return "n/a".into();
    }
    format!("{:.1}%", n as f64 * 100.0 / of as f64)
}

fn render_tally(out: &mut String, label: &str, t: &Tally) {
    let saved = t.chunks - t.kept;
    let _ = writeln!(out, "{label}");
    let _ = writeln!(out, "  documents:                         {}", t.docs);
    let _ = writeln!(out, "  chunks:                            {}", t.chunks);
    let _ = writeln!(out, "  chunks kept by the rule:           {}", t.kept);
    let _ = writeln!(
        out,
        "  chunks saved:                      {} ({})",
        saved,
        pct(saved, t.chunks)
    );
    let _ = writeln!(
        out,
        "  documents with no matching heading: {} ({})",
        t.docs_without_match,
        pct(t.docs_without_match, t.docs)
    );
    let _ = writeln!(
        out,
        "  documents shared with another collection: {} ({})",
        t.docs_shared_with_other_collection,
        pct(t.docs_shared_with_other_collection, t.docs)
    );
}

/// Measure every distinct active document of `collection`. Read-only. Returns the tally over all
/// documents and the tally over the documents that split into more than one chunk.
fn measure(path: &Path, collection: &str) -> Result<(Tally, Tally)> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("open {} read-only", path.display()))?;
    let mut stmt = conn.prepare(
        "SELECT d.hash, d.path, c.doc FROM documents d JOIN content c ON c.hash = d.hash \
         WHERE d.active = 1 AND d.collection = ?1 ORDER BY d.hash, d.path",
    )?;
    let mut shared_stmt = conn.prepare(
        "SELECT 1 FROM documents WHERE active = 1 AND collection <> ?1 AND hash = ?2 LIMIT 1",
    )?;
    let mut rows = stmt.query([collection])?;
    let mut all = Tally::default();
    let mut multi = Tally::default();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(row) = rows.next()? {
        let hash: String = row.get(0)?;
        let doc_path: String = row.get(1)?;
        let doc: String = row.get(2)?;
        if !seen.insert(hash.clone()) {
            continue;
        }
        let chunks = chunk_document_for_path(&doc_path, &doc);
        let ranges = selected_ranges(&doc);
        let kept = chunks
            .iter()
            .filter(|c| overlaps(&ranges, c.pos, c.pos + c.text.len()))
            .count();
        let shared = shared_stmt.exists(rusqlite::params![collection, hash])?;
        all.add_doc(chunks.len(), kept, shared);
        if chunks.len() > 1 {
            multi.add_doc(chunks.len(), kept, shared);
        }
    }
    Ok((all, multi))
}

#[test]
#[ignore = "reads the index named by RQMD_MEASURE_INDEX; run by hand with --nocapture"]
fn section_embed_measurement() -> Result<()> {
    let path = std::env::var_os(ENV_INDEX)
        .map(PathBuf::from)
        .with_context(|| format!("set {ENV_INDEX} to the index.sqlite path"))?;
    let collection = std::env::var(ENV_COLLECTION)
        .with_context(|| format!("set {ENV_COLLECTION} to the collection name"))?;
    let (all, multi) = measure(&path, &collection)?;
    let mut out = String::new();
    let _ = writeln!(out, "patterns: {PATTERNS:?}");
    render_tally(&mut out, "all documents", &all);
    render_tally(&mut out, "documents of more than one chunk", &multi);
    println!("{out}");
    anyhow::ensure!(all.docs > 0, "the collection has no active documents");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_runs_to_the_next_heading_of_the_same_or_higher_level() {
        let doc = "# T\n\n## Summary\nbody\n### Detail\nmore\n## Other\nx\n";
        let r = selected_ranges(doc);
        assert_eq!(r.len(), 1);
        assert_eq!(&doc[r[0].0..r[0].1], "## Summary\nbody\n### Detail\nmore\n");
    }

    #[test]
    fn last_section_runs_to_the_end() {
        let doc = "# T\n## TL;DR\nshort\n";
        let r = selected_ranges(doc);
        assert_eq!(r, vec![(4, doc.len())]);
    }

    #[test]
    fn headings_in_fences_and_non_headings_do_not_count() {
        let doc = "# T\n```\n## Summary\n```\n#Summary\ntext\n";
        assert!(selected_ranges(doc).is_empty());
    }

    #[test]
    fn prefix_match_is_case_insensitive() {
        assert!(matches_pattern("Summary of work"));
        assert!(matches_pattern("KEY POINTS"));
        assert!(!matches_pattern("Not a summary"));
    }

    #[test]
    fn overlap_is_half_open() {
        assert!(overlaps(&[(10, 20)], 19, 30));
        assert!(!overlaps(&[(10, 20)], 20, 30));
        assert!(!overlaps(&[(10, 20)], 0, 10));
    }
}
