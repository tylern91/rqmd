use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use rqmd_core::{SearchResult, extract_snippet, section_numbers, snap_char_boundary_backward};

/// Output format shared by every `--format` flag in the CLI. Not every
/// variant makes sense for every command — `print_document` rejects the
/// list-oriented variants explicitly rather than silently rendering CLI
/// output for a format it doesn't implement.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Human-readable, colorized terminal output (default).
    Cli,
    Json,
    Csv,
    #[value(alias = "markdown")]
    Md,
    Xml,
    /// Real, absolute filesystem paths, one per line — pipe-friendly.
    Files,
}

impl Format {
    fn as_str(self) -> &'static str {
        match self {
            Format::Cli => "cli",
            Format::Json => "json",
            Format::Csv => "csv",
            Format::Md => "md",
            Format::Xml => "xml",
            Format::Files => "files",
        }
    }
}

/// Join a collection's root filesystem path with a document's relative path
/// to produce a real, absolute path usable outside rqmd (`cat`, `xargs`, …).
pub fn resolve_absolute_path(collection_root: &str, rel_path: &str) -> String {
    Path::new(collection_root)
        .join(rel_path)
        .to_string_lossy()
        .into_owned()
}

// ── ANSI helpers ──────────────────────────────────────────────────────────────

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RESET: &str = "\x1b[0m";

/// Whether the environment allows any ANSI styling: not when `NO_COLOR` is set
/// or the terminal is `dumb`. The TTY check is separate, per stream.
fn colors_permitted(no_color: bool, term: Option<&str>) -> bool {
    !no_color && term != Some("dumb")
}

fn env_colors_permitted() -> bool {
    colors_permitted(
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var("TERM").ok().as_deref(),
    )
}

/// The one gate for ANSI escapes written to stdout.
pub(crate) fn ansi_enabled() -> bool {
    env_colors_permitted() && atty_stdout()
}

/// The same gate for escapes written to stderr, which can be redirected
/// independently of stdout.
pub(crate) fn ansi_enabled_stderr() -> bool {
    env_colors_permitted() && atty_stderr()
}

/// ANSI styling bound to one output stream: every method returns its input
/// unchanged when the stream does not take escapes.
#[derive(Clone, Copy)]
pub(crate) struct Paint {
    on: bool,
}

impl Paint {
    pub(crate) fn stdout() -> Self {
        Self { on: ansi_enabled() }
    }

    pub(crate) fn stderr() -> Self {
        Self {
            on: ansi_enabled_stderr(),
        }
    }

    #[cfg(test)]
    pub(crate) fn plain() -> Self {
        Self { on: false }
    }

    fn wrap(self, code: &str, s: impl std::fmt::Display) -> String {
        if self.on {
            format!("{code}{s}{RESET}")
        } else {
            s.to_string()
        }
    }

    pub(crate) fn bold(self, s: impl std::fmt::Display) -> String {
        self.wrap(BOLD, s)
    }

    pub(crate) fn dim(self, s: impl std::fmt::Display) -> String {
        self.wrap(DIM, s)
    }

    pub(crate) fn cyan(self, s: impl std::fmt::Display) -> String {
        self.wrap(CYAN, s)
    }

    pub(crate) fn green(self, s: impl std::fmt::Display) -> String {
        self.wrap(GREEN, s)
    }

    pub(crate) fn yellow(self, s: impl std::fmt::Display) -> String {
        self.wrap(YELLOW, s)
    }
}

/// Check if stdout is a TTY — used to gate colors and interactive progress.
fn atty_stdout() -> bool {
    libc_isatty(1)
}

/// Check if stderr is a TTY — used to gate progress bar output.
pub fn atty_stderr() -> bool {
    libc_isatty(2)
}

// We link against libc via the standard library — just call isatty directly.
#[cfg(unix)]
#[allow(unsafe_code)]
fn libc_isatty(fd: i32) -> bool {
    unsafe extern "C" {
        fn isatty(fd: i32) -> i32;
    }
    // SAFETY: `isatty` takes a plain integer fd and touches no memory; an invalid fd
    // just returns 0.
    unsafe { isatty(fd) != 0 }
}

#[cfg(not(unix))]
fn libc_isatty(_fd: i32) -> bool {
    false
}

/// Terminal column count for stderr, via TIOCGWINSZ ioctl.
/// Returns None if not a tty or the syscall fails.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn term_width() -> Option<usize> {
    #[repr(C)]
    struct Winsize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }
    unsafe extern "C" {
        // ioctl is variadic (int ioctl(int, unsigned long, ...)).
        // On arm64/AAPCS64 variadic and fixed args use different calling conventions,
        // so the declaration MUST use `...` or the third argument lands in the wrong
        // register and the ioctl returns garbage / leaves ws_col = 0 on Apple Silicon.
        fn ioctl(
            fd: std::os::raw::c_int,
            request: std::os::raw::c_ulong,
            ...
        ) -> std::os::raw::c_int;
    }
    // TIOCGWINSZ constant differs by platform.
    #[cfg(target_os = "macos")]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x4008_7468;
    #[cfg(not(target_os = "macos"))]
    const TIOCGWINSZ: std::os::raw::c_ulong = 0x5413;
    let mut ws = Winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes one `winsize` through the pointer, and `Winsize` is a
    // `repr(C)` match for it that lives for the duration of the call.
    let rc = unsafe { ioctl(2, TIOCGWINSZ, &mut ws as *mut Winsize) };
    if rc == 0 && ws.ws_col > 0 {
        Some(ws.ws_col as usize)
    } else {
        None
    }
}

#[cfg(not(unix))]
pub fn term_width() -> Option<usize> {
    None
}

/// Fit `s` to exactly `width` visible columns.
///
/// Truncates if longer, space-pads if shorter (so a shorter new line erases a
/// longer previous one).  ANSI SGR escapes (`\x1b[…m`) are copied through and
/// do NOT count toward width.  When the input carried an escape, a trailing
/// reset is appended so a mid-color truncation cannot bleed; a plain input
/// stays plain.  Char-based — no byte slicing, UTF-8 safe.
pub fn fit_to_width(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut visible = 0usize;
    let mut in_escape = false;
    let mut styled = false;
    for c in s.chars() {
        if in_escape {
            out.push(c);
            if c == 'm' {
                in_escape = false;
            }
            continue;
        }
        if c == '\x1b' {
            in_escape = true;
            styled = true;
            out.push(c);
            continue;
        }
        if visible >= width {
            break;
        }
        out.push(c);
        visible += 1;
    }
    if styled {
        out.push_str(RESET);
    }
    if visible < width {
        out.push_str(&" ".repeat(width - visible));
    }
    out
}

/// How live progress reaches stderr.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProgressMode {
    /// stderr is not a terminal: no progress output.
    Off,
    /// A terminal that can rewrite a line: redraw it in place.
    Redraw,
    /// A `dumb` terminal (screen readers, serial consoles): plain lines, each
    /// ending in a newline, never a carriage-return redraw.
    Lines,
}

impl ProgressMode {
    pub fn detect() -> Self {
        Self::from_terminal(atty_stderr(), std::env::var("TERM").ok().as_deref())
    }

    fn from_terminal(stderr_is_tty: bool, term: Option<&str>) -> Self {
        match (stderr_is_tty, term) {
            (false, _) => Self::Off,
            (true, Some("dumb")) => Self::Lines,
            (true, _) => Self::Redraw,
        }
    }
}

/// One progress display: `show` and `stage` repaint (or print) a status line,
/// `clear` wipes a redrawn line before the summary prints. Writes to stderr
/// unless built with [`Progress::with_writer`].
pub struct Progress<W: Write = io::Stderr> {
    mode: ProgressMode,
    last_step: Option<usize>,
    out: W,
}

impl Progress {
    pub fn new(mode: ProgressMode) -> Self {
        Self::with_writer(mode, io::stderr())
    }
}

impl<W: Write> Progress<W> {
    pub fn with_writer(mode: ProgressMode, out: W) -> Self {
        Self {
            mode,
            last_step: None,
            out,
        }
    }

    pub fn is_active(&self) -> bool {
        self.mode != ProgressMode::Off
    }

    /// `true` when lines must stay free of glyph bars and cursor control.
    pub fn is_plain(&self) -> bool {
        self.mode == ProgressMode::Lines
    }

    fn redraw(&mut self, line: &str) {
        let w = term_width().unwrap_or(80).saturating_sub(1);
        let _ = write!(self.out, "\r{}", fit_to_width(line, w));
    }

    /// Show `line` for step `done` of `total`. Redraw mode repaints every
    /// call; plain mode prints a line each time `done` crosses a tenth of
    /// `total`, so a large run does not flood the output.
    pub fn show(&mut self, line: &str, done: usize, total: usize) {
        match self.mode {
            ProgressMode::Off => {}
            ProgressMode::Redraw => self.redraw(line),
            ProgressMode::Lines => {
                let step = (done * 10).checked_div(total).unwrap_or(0);
                if self.last_step != Some(step) {
                    self.last_step = Some(step);
                    let _ = writeln!(self.out, "{line}");
                }
            }
        }
    }

    /// Show `line` as the next stage of a run. Redraw mode repaints; plain
    /// mode always prints it as a line of its own.
    pub fn stage(&mut self, line: &str) {
        match self.mode {
            ProgressMode::Off => {}
            ProgressMode::Redraw => self.redraw(line),
            ProgressMode::Lines => {
                let _ = writeln!(self.out, "{line}");
            }
        }
    }

    pub fn clear(&mut self) {
        if self.mode == ProgressMode::Redraw {
            let _ = write!(self.out, "\r{}\r", " ".repeat(term_width().unwrap_or(80)));
        }
    }
}

fn b(s: &str) -> String {
    Paint::stdout().bold(s)
}
fn dim(s: &str) -> String {
    Paint::stdout().dim(s)
}
fn cyan(s: &str) -> String {
    Paint::stdout().cyan(s)
}
// ── Score formatting (mirrors qmd's formatScore) ──────────────────────────────

/// Format a score as a right-aligned percentage with color coding.
/// Mirrors `formatScore` in qmd.ts (lines 2025–2031).
pub fn format_score(score: f32) -> String {
    let pct = (score * 100.0).round() as i64;
    let pct_str = format!("{pct:>3}%");
    if !ansi_enabled() {
        return pct_str;
    }
    if score >= 0.7 {
        format!("{GREEN}{pct_str}{RESET}")
    } else if score >= 0.4 {
        format!("{YELLOW}{pct_str}{RESET}")
    } else {
        format!("{DIM}{pct_str}{RESET}")
    }
}

// ── Progress bar (mirrors qmd's renderProgressBar) ────────────────────────────

/// Render a filled/empty progress bar.
/// Mirrors `renderProgressBar` in qmd.ts (lines 1791–1796).
pub fn render_progress_bar(percent: f64, width: usize) -> String {
    let filled = ((percent / 100.0) * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    "█".repeat(filled) + &"░".repeat(empty)
}

// ── ETA formatting (mirrors qmd's formatETA) ──────────────────────────────────

/// Format elapsed/remaining seconds as "Xs", "Xm Ys", or "Xh Ym".
/// Mirrors `formatETA` in qmd.ts (line 305).
pub fn format_eta(secs: f64) -> String {
    let s = secs.round() as u64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

// ── Time-ago formatting (mirrors qmd's formatTimeAgo) ────────────────────────

/// Parse a fixed-format RFC-3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) to Unix seconds.
/// Returns None on parse failure (rather than crashing).
fn parse_rfc3339_utc(ts: &str) -> Option<u64> {
    // Expected format: "2024-06-29T12:34:56Z" (20 chars).
    let ts = ts.trim_end_matches('Z');
    let (date, time) = ts.split_once('T')?;
    let mut dp = date.splitn(3, '-');
    let y: u64 = dp.next()?.parse().ok()?;
    let mo: u64 = dp.next()?.parse().ok()?;
    let d: u64 = dp.next()?.parse().ok()?;
    let mut tp = time.splitn(3, ':');
    let h: u64 = tp.next()?.parse().ok()?;
    let m: u64 = tp.next()?.parse().ok()?;
    let s: u64 = tp.next().unwrap_or("0").parse().ok()?;

    // Days from civil epoch (inverse of format_rfc3339 in rqmd-core).
    let (y, mo) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = y / 400;
    let yoe = y % 400;
    let doy = (153 * mo + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe;
    let days = days.checked_sub(719_468)?;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// Format a stored RFC-3339 UTC timestamp as a human-readable "time ago" string.
/// Mirrors qmd's `formatTimeAgo` (qmd.ts:369).
pub fn format_time_ago(rfc3339: &str) -> String {
    let then = match parse_rfc3339_utc(rfc3339) {
        Some(s) => s,
        None => return rfc3339.to_string(),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now < then {
        return "just now".to_string();
    }
    let diff = now - then;
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else if diff < 7 * 86_400 {
        format!("{}d ago", diff / 86_400)
    } else {
        // Fall back to the date portion of the timestamp
        rfc3339.get(..10).unwrap_or(rfc3339).to_string()
    }
}

// ── Term highlighting (mirrors qmd's highlightTerms) ──────────────────────────

/// Highlight query terms (len ≥ 3) in bold+yellow when colors are enabled.
/// Mirrors `highlightTerms` in qmd.ts (lines 2013–2022).
pub fn highlight_terms(text: &str, query: &str) -> String {
    if !ansi_enabled() {
        return text.to_string();
    }
    highlight_terms_unconditional(text, query)
}

/// Core of [`highlight_terms`], factored out so it can be unit-tested
/// without depending on `ansi_enabled()`'s TTY check (stdout isn't a TTY
/// under `cargo test`, which would otherwise make this a no-op in tests).
fn highlight_terms_unconditional(text: &str, query: &str) -> String {
    let terms: Vec<&str> = query
        .split_whitespace()
        .filter(|t| t.chars().count() >= 3)
        .collect();
    if terms.is_empty() {
        return text.to_string();
    }
    let mut result = text.to_string();
    for term in &terms {
        let lower_term = term.to_lowercase();
        // Simple case-insensitive replacement: find and wrap each occurrence.
        let mut out = String::with_capacity(result.len());
        let lower_result = result.to_lowercase();
        let mut last = 0;
        let mut pos = 0;
        while pos < lower_result.len() {
            if let Some(idx) = lower_result[pos..].find(lower_term.as_str()) {
                let raw_start = pos + idx;
                // `raw_start` is a byte offset found in `lower_result`, which
                // can diverge in byte length from `result` under case
                // folding (e.g. Turkish İ is 2 bytes but lowercases to 3;
                // Kelvin sign K is 3 bytes but lowercases to 1) — snap onto
                // real char boundaries in `result` before slicing it.
                let start = snap_char_boundary_backward(&result, raw_start.min(result.len()));
                let end = snap_char_boundary_backward(
                    &result,
                    (raw_start + term.len()).min(result.len()),
                )
                .max(start);
                out.push_str(&result[last..start]);
                out.push_str(&format!("{YELLOW}{BOLD}{}{RESET}", &result[start..end]));
                last = end;
                pos = (raw_start + lower_term.len()).max(pos + 1);
            } else {
                break;
            }
        }
        out.push_str(&result[last..]);
        result = out;
    }
    result
}

// ── Format dispatch ───────────────────────────────────────────────────────────

pub fn print_results(
    results: &[SearchResult],
    format: Format,
    show_full: bool,
    query: &str,
    roots: &HashMap<String, String>,
) {
    match format {
        Format::Json => print_json(results, show_full, query),
        Format::Csv => print_csv(results, show_full, query),
        Format::Md => print_markdown(results, show_full, query),
        Format::Xml => print_xml(results, show_full, query),
        Format::Files => print_files(results, roots),
        Format::Cli => print_cli(results, show_full, query),
    }
}

// ── CLI (colored terminal) ────────────────────────────────────────────────────
// Mirrors `outputResults` CLI branch in qmd.ts (lines 2212–2296).

fn print_cli(results: &[SearchResult], show_full: bool, query: &str) {
    if results.is_empty() {
        // qmd prints to stdout (not stderr) for empty results
        println!("No results found.");
        return;
    }
    let sections = section_numbers(results);
    for (i, r) in results.iter().enumerate() {
        let snippet_info = extract_snippet(
            &r.body,
            query,
            500,
            r.best_chunk_pos,
            r.best_chunk.chars().count(),
        );

        // Only show :line if a query term matches the snippet body (after the header line).
        let snippet_body_lower = snippet_info
            .snippet
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        let has_match = query
            .split_whitespace()
            .any(|t| !t.is_empty() && snippet_body_lower.contains(&t.to_lowercase()));
        let line_info = if has_match {
            format!(":{}", snippet_info.line)
        } else {
            String::new()
        };

        let docid_str = dim(&format!(" #{}", r.docid));
        // A file listed more than once says which section this is, in words.
        let section_str = sections[i]
            .map(|(n, of)| dim(&format!(" (section {n} of {of})")))
            .unwrap_or_default();
        // Line 1: path:line #docid (section n of m)
        println!(
            "{}{}{docid_str}{section_str}",
            cyan(&r.file),
            dim(&line_info)
        );

        // Line 2: Title (if present)
        if !r.title.is_empty() {
            println!("{}", b(&format!("Title: {}", r.title)));
        }

        // Line 3: Context (if present)
        if let Some(ref ctx) = r.context
            && !ctx.is_empty()
        {
            println!("{}", dim(&format!("Context: {ctx}")));
        }

        // Line 4: Score
        println!("Score: {}", b(&format_score(r.score)));

        // Blank line before snippet
        println!();

        // Snippet (or full body with --full)
        let content = if show_full {
            r.body.as_str()
        } else {
            snippet_info.snippet.as_str()
        };
        let highlighted = highlight_terms(content, query);
        println!("{highlighted}");

        // Double blank line between results (qmd prints "\n\n" between)
        if i < results.len() - 1 {
            println!("\n");
        }
    }
}

// ── JSON ──────────────────────────────────────────────────────────────────────
// Mirrors `outputResults` JSON branch in qmd.ts (lines 2175–2199).

fn print_json(results: &[SearchResult], show_full: bool, query: &str) {
    if results.is_empty() {
        println!("[]");
        return;
    }
    let arr = results_json(results, show_full, query);
    println!("{}", serde_json::to_string_pretty(&arr).unwrap_or_default());
}

fn results_json(results: &[SearchResult], show_full: bool, query: &str) -> Vec<serde_json::Value> {
    results
        .iter()
        .map(|r| {
            let snippet_info = extract_snippet(
                &r.body,
                query,
                300,
                r.best_chunk_pos,
                r.best_chunk.chars().count(),
            );
            let score_rounded = (r.score * 100.0).round() / 100.0;
            let mut obj = serde_json::json!({
                "docid": format!("#{}", r.docid),
                "score": score_rounded,
                "file": r.file,
                "line": snippet_info.line,
                "title": r.title,
                "rerank_score": r.rerank_score,
            });
            if let Some(ref ctx) = r.context {
                obj["context"] = serde_json::Value::String(ctx.clone());
            }
            if show_full {
                obj["body"] = serde_json::Value::String(r.body.clone());
            } else {
                obj["snippet"] = serde_json::Value::String(snippet_info.snippet);
            }
            obj
        })
        .collect()
}

// ── CSV ───────────────────────────────────────────────────────────────────────
// Mirrors `outputResults` CSV branch in qmd.ts (lines 2326–2347).

fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn print_csv(results: &[SearchResult], show_full: bool, query: &str) {
    println!("docid,score,file,title,context,line,snippet");
    for r in results {
        let snippet_info = extract_snippet(
            &r.body,
            query,
            500,
            r.best_chunk_pos,
            r.best_chunk.chars().count(),
        );
        let content = if show_full {
            &r.body
        } else {
            &snippet_info.snippet
        };
        let ctx = r.context.as_deref().unwrap_or("");
        println!(
            "#{},{:.4},{},{},{},{},{}",
            r.docid,
            r.score,
            csv_field(&r.file),
            csv_field(&r.title),
            csv_field(ctx),
            snippet_info.line,
            csv_field(content),
        );
    }
}

// ── Markdown ──────────────────────────────────────────────────────────────────
// Mirrors `outputResults` md branch in qmd.ts (lines 2297–2313).

fn print_markdown(results: &[SearchResult], show_full: bool, query: &str) {
    let sections = section_numbers(results);
    for (r, section) in results.iter().zip(sections) {
        let heading = if r.title.is_empty() {
            &r.file
        } else {
            &r.title
        };
        let snippet_info = extract_snippet(
            &r.body,
            query,
            500,
            r.best_chunk_pos,
            r.best_chunk.chars().count(),
        );
        let content = if show_full {
            r.body.trim()
        } else {
            snippet_info.snippet.trim_end()
        };
        let docid_line = format!("**docid:** `#{}`\n", r.docid);
        let section_line = section
            .map(|(n, of)| format!("**section:** {n} of {of}\n"))
            .unwrap_or_default();
        let ctx_line = r
            .context
            .as_deref()
            .map(|c| format!("**context:** {c}\n"))
            .unwrap_or_default();
        println!(
            "---\n# {heading}\n**file:** `{}`\n{docid_line}{section_line}{ctx_line}\n{content}\n",
            r.file
        );
    }
}

// ── XML ───────────────────────────────────────────────────────────────────────
// Mirrors `outputResults` xml branch in qmd.ts (lines 2314–2324).

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn print_xml(results: &[SearchResult], show_full: bool, query: &str) {
    if results.is_empty() {
        println!("<results></results>");
        return;
    }
    let sections = section_numbers(results);
    for (r, section) in results.iter().zip(sections) {
        let snippet_info = extract_snippet(
            &r.body,
            query,
            500,
            r.best_chunk_pos,
            r.best_chunk.chars().count(),
        );
        let content = if show_full {
            r.body.as_str()
        } else {
            snippet_info.snippet.as_str()
        };
        let section_attr = section
            .map(|(n, of)| format!(" section=\"{n} of {of}\""))
            .unwrap_or_default();
        let title_attr = if r.title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{}\"", xml_escape(&r.title))
        };
        let ctx_attr = r
            .context
            .as_deref()
            .map(|c| format!(" context=\"{}\"", xml_escape(c)))
            .unwrap_or_default();
        println!(
            "<file docid=\"#{}\" name=\"{}\"{section_attr}{title_attr}{ctx_attr}>\n{}\n</file>\n",
            xml_escape(&r.docid),
            xml_escape(&r.file),
            xml_escape(content),
        );
    }
}

// ── Files ─────────────────────────────────────────────────────────────────────
// Mirrors `outputResults` files branch in qmd.ts (lines 2200–2211).

fn print_files(results: &[SearchResult], roots: &HashMap<String, String>) {
    let mut seen = std::collections::HashSet::new();
    // A file with several sections is listed once.
    for r in results.iter().filter(|r| seen.insert(r.file.as_str())) {
        match roots.get(&r.collection) {
            Some(root) => println!("{}", resolve_absolute_path(root, &r.path)),
            None => eprintln!(
                "rqmd: warning: unknown collection {:?} for {} — skipping in --format files output",
                r.collection, r.file
            ),
        }
    }
}

// ── Document output (for get / multi-get) ────────────────────────────────────

/// `abs_path` is the document's real absolute filesystem path, pre-resolved
/// by the caller (collection root + relative path) — required for
/// `Format::Files` and ignored otherwise.
pub fn print_document(
    file: &str,
    title: &str,
    body: &str,
    format: Format,
    max_lines: Option<usize>,
    line_numbers: bool,
    abs_path: Option<&str>,
) -> Result<()> {
    let text = if let Some(max) = max_lines {
        body.lines().take(max).collect::<Vec<_>>().join("\n")
    } else {
        body.to_string()
    };

    match format {
        Format::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "file": file,
                    "title": title,
                    "body": text,
                }))
                .unwrap_or_default()
            );
        }
        Format::Files => {
            let path = abs_path.context(
                "cannot resolve an absolute path for --format files (unknown collection)",
            )?;
            println!("{path}");
        }
        Format::Cli => {
            println!("{}", b(&format!("# {title}")));
            println!("{}", dim(&format!("── {file} ──")));
            println!();
            if line_numbers {
                for (i, line) in text.lines().enumerate() {
                    println!("{:>4}  {line}", i + 1);
                }
            } else {
                println!("{text}");
            }
        }
        Format::Csv | Format::Md | Format::Xml => {
            bail!(
                "--format {} is not supported for this command — use cli, json, or files",
                format.as_str()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(rerank_score: Option<f32>) -> SearchResult {
        SearchResult {
            file: "rqmd://notes/a.md".into(),
            title: "A".into(),
            body: "alpha".into(),
            best_chunk: "alpha".into(),
            best_chunk_pos: 0,
            score: 0.5,
            rerank_score,
            docid: "abc123".into(),
            collection: "notes".into(),
            path: "a.md".into(),
            context: None,
        }
    }

    #[test]
    fn json_carries_rerank_score_as_number_or_null() {
        let out = results_json(&[result(Some(0.25)), result(None)], false, "alpha");
        assert_eq!(out[0]["rerank_score"], serde_json::json!(0.25));
        assert!(out[1]["rerank_score"].is_null());
        assert_eq!(out[0]["score"], out[1]["score"]);
    }

    #[test]
    fn highlight_terms_handles_turkish_capital_i_growing_under_lowercasing() {
        // 'İ' (U+0130, LATIN CAPITAL LETTER I WITH DOT ABOVE) is 2 bytes but
        // lowercases to 3 bytes ("i" + combining dot above). A naive byte
        // offset found in `text.to_lowercase()` then lands one byte inside
        // the following 2-byte 'é' when sliced against the original
        // (unlowered) string — this must snap to a char boundary instead
        // of panicking with "byte index N is not a char boundary".
        let text = "\u{0130}ééé";
        let result = highlight_terms_unconditional(text, "ééé");
        let expected = format!("\u{0130}{YELLOW}{BOLD}ééé{RESET}");
        assert_eq!(result, expected);
    }

    #[test]
    fn highlight_terms_handles_kelvin_sign_shrinking_under_lowercasing() {
        // Kelvin sign 'K' (U+212A) is 3 bytes but lowercases to plain 'k'
        // (1 byte). The resulting offset shift lands inside the original
        // 3-byte 'K' itself when sliced — this must snap to a char boundary
        // instead of panicking.
        let text = "\u{212A}ééé";
        let result = highlight_terms_unconditional(text, "ééé");
        let expected = format!("{YELLOW}{BOLD}\u{212A}éé{RESET}é");
        assert_eq!(result, expected);
    }

    // ── CSV escaping contract ───────────────────────────────────────────────
    // `print_csv` is the only caller, and it never gets its own regression
    // test since it just prints — this is the actual contract.

    #[test]
    fn csv_field_leaves_plain_text_unquoted() {
        assert_eq!(csv_field("plain text"), "plain text");
    }

    #[test]
    fn csv_field_quotes_a_value_containing_a_comma() {
        assert_eq!(csv_field("a,b"), "\"a,b\"");
    }

    #[test]
    fn csv_field_quotes_a_value_containing_a_newline() {
        assert_eq!(csv_field("line1\nline2"), "\"line1\nline2\"");
    }

    #[test]
    fn csv_field_quotes_and_doubles_embedded_quotes() {
        let input = "say \"hi\"";
        let expected = "\"say \"\"hi\"\"\"";
        assert_eq!(csv_field(input), expected);
    }

    #[test]
    fn csv_field_quotes_and_escapes_comma_and_quote_together() {
        let input = "a,\"b";
        let expected = "\"a,\"\"b\"";
        assert_eq!(csv_field(input), expected);
    }

    // ── fit_to_width ─────────────────────────────────────────────────────────

    #[test]
    fn fit_to_width_pads_shorter_strings() {
        assert_eq!(fit_to_width("ab", 5), "ab   ");
    }

    #[test]
    fn fit_to_width_pads_a_styled_string_after_the_reset_code() {
        assert_eq!(
            fit_to_width(&format!("{BOLD}ab"), 5),
            format!("{BOLD}ab{RESET}   ")
        );
    }

    #[test]
    fn fit_to_width_leaves_an_exact_width_string_unpadded() {
        assert_eq!(fit_to_width("abc", 3), "abc");
    }

    #[test]
    fn fit_to_width_truncates_longer_strings() {
        assert_eq!(fit_to_width("abcdef", 3), "abc");
        assert_eq!(
            fit_to_width(&format!("{BOLD}abcdef"), 3),
            format!("{BOLD}abc{RESET}")
        );
    }

    #[test]
    fn fit_to_width_counts_multi_byte_chars_not_bytes() {
        // 'é' is 2 bytes in UTF-8 — width is a *character* count, so one
        // 'é' fills a width of 1, and a second one gets truncated rather
        // than the first being cut mid-byte.
        assert_eq!(fit_to_width("é", 1), "é");
        assert_eq!(fit_to_width("éé", 1), "é");
    }

    // ── colour and progress policy ───────────────────────────────────────────

    #[test]
    fn colors_are_off_for_no_color_and_dumb_terminals() {
        assert!(colors_permitted(false, Some("xterm-256color")));
        assert!(colors_permitted(false, None));
        assert!(!colors_permitted(true, Some("xterm-256color")));
        assert!(!colors_permitted(false, Some("dumb")));
    }

    #[test]
    fn paint_off_returns_text_unchanged() {
        let p = Paint::plain();
        assert_eq!(p.bold("x"), "x");
        assert_eq!(p.yellow(12), "12");
    }

    #[test]
    fn paint_on_wraps_in_an_escape_and_a_reset() {
        let p = Paint { on: true };
        assert_eq!(p.green("ok"), format!("{GREEN}ok{RESET}"));
    }

    #[test]
    fn progress_mode_follows_stderr_tty_and_term() {
        use ProgressMode::*;
        assert_eq!(ProgressMode::from_terminal(false, Some("xterm")), Off);
        assert_eq!(ProgressMode::from_terminal(false, Some("dumb")), Off);
        assert_eq!(ProgressMode::from_terminal(true, Some("xterm")), Redraw);
        assert_eq!(ProgressMode::from_terminal(true, None), Redraw);
        assert_eq!(ProgressMode::from_terminal(true, Some("dumb")), Lines);
    }

    // ── format_eta ───────────────────────────────────────────────────────────

    #[test]
    fn format_eta_formats_seconds_minutes_and_hours() {
        assert_eq!(format_eta(45.0), "45s");
        assert_eq!(format_eta(90.0), "1m 30s");
        assert_eq!(format_eta(3661.0), "1h 1m");
    }

    #[test]
    fn format_eta_rounds_before_bucketing_so_59_point_6_becomes_a_minute() {
        // `secs.round()` happens before the `< 60` check, so 59.6 rounds up
        // to 60 and falls into the minutes branch rather than "60s".
        assert_eq!(format_eta(59.6), "1m 0s");
    }

    // ── render_progress_bar ────────────────────────────────────────────────

    #[test]
    fn render_progress_bar_fills_proportionally_to_percent() {
        assert_eq!(render_progress_bar(0.0, 10), "░".repeat(10));
        assert_eq!(render_progress_bar(100.0, 10), "█".repeat(10));
        assert_eq!(
            render_progress_bar(50.0, 10),
            format!("{}{}", "█".repeat(5), "░".repeat(5))
        );
    }

    // ── xml_escape ───────────────────────────────────────────────────────────

    #[test]
    fn xml_escape_escapes_all_five_special_characters() {
        assert_eq!(
            xml_escape("<a & b> \"c\" 'd'"),
            "&lt;a &amp; b&gt; &quot;c&quot; &apos;d&apos;"
        );
    }

    // ── resolve_absolute_path ──────────────────────────────────────────────

    #[test]
    fn resolve_absolute_path_joins_collection_root_and_relative_path() {
        assert_eq!(
            resolve_absolute_path("/repo/notes", "sub/doc.md"),
            "/repo/notes/sub/doc.md"
        );
    }

    // ── format_score ─────────────────────────────────────────────────────────

    #[test]
    fn format_score_right_aligns_and_rounds_to_a_percentage() {
        // Under `cargo test`, stdout is captured (not a TTY), so
        // `ansi_enabled()` is false and only the plain, right-aligned
        // percentage string is reachable — the color branches are gated on
        // a TTY check this test environment can never satisfy.
        assert_eq!(format_score(0.0), "  0%");
        assert_eq!(format_score(0.5), " 50%");
        assert_eq!(format_score(1.0), "100%");
    }

    // ── format_time_ago ──────────────────────────────────────────────────────

    #[test]
    fn format_time_ago_falls_back_to_the_date_after_a_week() {
        assert_eq!(format_time_ago("2020-01-01T00:00:00Z"), "2020-01-01");
    }

    #[test]
    fn format_time_ago_reports_just_now_for_a_future_timestamp() {
        assert_eq!(format_time_ago("2099-01-01T00:00:00Z"), "just now");
    }

    #[test]
    fn format_time_ago_returns_the_input_unchanged_on_unparseable_timestamps() {
        assert_eq!(format_time_ago("not-a-timestamp"), "not-a-timestamp");
    }
}
