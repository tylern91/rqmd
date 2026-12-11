use anyhow::Result;
use clap::{ArgAction, Args, Parser, Subcommand};

mod commands;
mod daemon;
mod document;
mod exclusions;
mod exit;
mod format;
mod hook;
mod signals;
mod store;

/// rqmd — hybrid local document search
#[derive(Parser)]
#[command(name = "rqmd", version, about, long_about = None)]
struct Cli {
    /// Override the index directory (default: ~/.cache/rqmd/)
    #[arg(long, env = "RQMD_INDEX_DIR", global = true)]
    index_dir: Option<String>,

    /// Inference backend: llama (default, GGUF via llama-cpp-2) or ort (ONNX Runtime)
    #[arg(long, env = "RQMD_INFERENCE_BACKEND", global = true)]
    backend: Option<String>,

    /// ORT execution provider: auto (default), coreml, cuda, directml, cpu
    #[arg(long, env = "RQMD_ORT_EP", global = true)]
    ort_ep: Option<String>,

    /// Show native model-loading and inference logs (also enabled by RUST_LOG)
    #[arg(short = 'v', long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Commands,
}

/// Shared `-c/--collection`, `-n`, `--per-file`, `--format`, `--full` flags for the
/// three search commands (`Query`, `Search`, `Vsearch`) — flattened rather than
/// repeated on each variant.
#[derive(Args)]
struct SearchScopeArgs {
    /// Scope to a collection (repeatable, OR-matched): -c docs -c notes
    #[arg(short = 'c', long, action = ArgAction::Append)]
    collection: Vec<String>,
    #[arg(short = 'n', default_value = "10")]
    num: usize,
    /// Sections of one file to return, best first (1 to 5; default 1)
    #[arg(long, default_value_t = 1, value_name = "N")]
    per_file: usize,
    /// Rank newer files higher: a file's score is multiplied by a factor that falls with the
    /// age of the file (its mtime) and halves its excess over 50% every HALF_LIFE, such as
    /// 30d, 2w or 12h. Older files are never dropped. Off unless given.
    #[arg(long, value_name = "HALF_LIFE", value_parser = rqmd_core::parse_half_life)]
    recency: Option<std::time::Duration>,
    #[arg(long, value_enum, default_value = "cli")]
    format: format::Format,
    #[arg(long)]
    full: bool,
}

impl SearchScopeArgs {
    /// The library options these flags select.
    fn search_options(&self) -> rqmd_core::SearchOptions {
        rqmd_core::SearchOptions {
            per_file: self.per_file,
            recency: self.recency.map(rqmd_core::Recency::new),
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Hybrid search: BM25 + vector + rerank (recommended)
    Query {
        query: String,
        #[command(flatten)]
        scope: SearchScopeArgs,
        #[arg(long)]
        no_rerank: bool,
        /// Optional context/intent to steer query expansion and reranking.
        #[arg(long)]
        intent: Option<String>,
        /// Skip the LLM query-expansion / HyDE round-trip (faster; pure hybrid retrieval).
        #[arg(long, env = "RQMD_NO_EXPAND")]
        no_expand: bool,
        /// Give up after this many seconds (exit 124). Checked between stages — a model
        /// call already running is not interrupted — and starts once the index is open.
        /// Once results exist, running out of time during reranking returns them in
        /// fusion order with a note on stderr and exit 0 (see --timeout-strict).
        #[arg(long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// With --timeout: exit 124 when time runs out before reranking, instead of
        /// returning the results in fusion order.
        #[arg(long, requires = "timeout")]
        timeout_strict: bool,
        /// Reuse expansion output and rerank scores from earlier queries, and store new
        /// ones, in model_cache.sqlite next to the index. Off by default: the file keeps
        /// query-derived text and scores on disk.
        #[arg(long, env = "RQMD_QUERY_CACHE", action = ArgAction::SetTrue,
              value_parser = clap::builder::BoolishValueParser::new())]
        cache: bool,
        /// Turn the query cache off for this run, even when --cache or RQMD_QUERY_CACHE is set
        #[arg(long)]
        no_cache: bool,
        /// Diagnostic: print per-stage durations and counts to stderr after the results.
        #[arg(long, hide = true)]
        timings: bool,
    },
    /// Full-text keyword search (BM25 only, no LLM)
    Search {
        query: String,
        #[command(flatten)]
        scope: SearchScopeArgs,
    },
    /// Vector similarity search (no rerank)
    Vsearch {
        query: String,
        #[command(flatten)]
        scope: SearchScopeArgs,
    },
    /// Find documents most similar to an already-indexed one (by path or #docid)
    Similar {
        path: String,
        #[arg(short = 'n', default_value = "10")]
        num: usize,
        #[arg(long, value_enum, default_value = "cli")]
        format: format::Format,
    },
    /// Get document by path or docid (#abc123)
    Get {
        path: String,
        #[arg(short = 'l', long)]
        max_lines: Option<usize>,
        #[arg(long)]
        no_line_numbers: bool,
        #[arg(long, value_enum, default_value = "cli")]
        format: format::Format,
    },
    /// Get multiple documents by glob or comma-separated list
    #[command(name = "multi-get")]
    MultiGet {
        pattern: String,
        /// Scope to a collection (repeatable, OR-matched): -c docs -c notes
        #[arg(short = 'c', long, action = ArgAction::Append)]
        collection: Vec<String>,
        #[arg(short = 'l', long)]
        max_lines: Option<usize>,
        #[arg(long, value_enum, default_value = "cli")]
        format: format::Format,
    },
    /// List collections or files in a collection
    Ls {
        /// Collection or collection/path prefix
        path: Option<String>,
    },
    /// Collection management
    #[command(subcommand)]
    Collection(CollectionCommand),
    /// Context management
    #[command(subcommand)]
    Context(ContextCommand),
    /// Move embedding vectors between indexes that hold the same documents
    #[command(subcommand)]
    Vectors(VectorsCommand),
    /// Create a project-local .rqmd/ index
    Init,
    /// Show index status and collections
    Status,
    /// Generate vector embeddings (requires models)
    Embed {
        #[arg(short = 'c', long)]
        collection: Option<String>,
        /// Clear all vectors and re-embed from scratch (repairs a diverged index)
        #[arg(long)]
        rebuild: bool,
        /// Reclaim orphaned vectors and unreferenced content — no model, no re-embed
        #[arg(long, conflicts_with_all = ["rebuild", "collection"])]
        cleanup: bool,
        /// Stop after this many seconds (exit 124). Work embedded so far is saved and a
        /// rerun resumes. Checked between documents; starts once the index is open.
        #[arg(long, value_name = "SECS", conflicts_with = "cleanup",
              value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// Delete the query cache (model_cache.sqlite) — no model, the index is untouched
        #[arg(long, conflicts_with_all = ["rebuild", "collection", "cleanup", "timeout"])]
        clear_cache: bool,
    },
    /// Remove the write lock left by a crashed or hung `embed`/`update`
    Unlock {
        /// Allow removing a lock whose holder is alive but has made no progress
        /// for `RQMD_LOCK_STALE_SECS` (default 600)
        #[arg(long)]
        force: bool,
        /// Skip the interactive confirmation for `--force`
        #[arg(long, requires = "force")]
        yes: bool,
    },
    /// Re-index all collections
    Update {
        #[arg(short = 'c', long)]
        collection: Option<String>,
        /// Skip this collection: it is neither re-indexed nor pruned. Repeat
        /// the flag to skip several. Cannot be combined with `-c`
        #[arg(long, value_name = "NAME", conflicts_with = "collection")]
        exclude: Vec<String>,
        /// Run each collection's `update_command` hook even when the index
        /// directory was picked up implicitly from a project-local `.rqmd/`
        /// (that hook's command comes from whoever set up that repo, not you)
        #[arg(long)]
        run_hooks: bool,
        /// Re-read and re-hash every file, ignoring the recorded size and
        /// mtime that normally let unchanged files be skipped
        #[arg(long)]
        full: bool,
        /// Index a collection of a project-local `.rqmd/` index even when its
        /// directory resolves outside the project directory. Without it such a
        /// collection is skipped (nothing is read, nothing is pruned), because
        /// the index file may come from a repo someone else authored.
        #[arg(long)]
        allow_external_paths: bool,
    },
    /// Keep the full-text index current while files change (never embeds, never runs hooks)
    Watch {
        #[arg(short = 'c', long)]
        collection: Option<String>,
        /// Seconds between checks of the collections for changes
        #[arg(long, value_name = "SECS", default_value = "5",
              value_parser = clap::value_parser!(u64).range(1..))]
        interval: u64,
        /// Index a collection of a project-local `.rqmd/` index even when its
        /// directory resolves outside the project directory. Without it such a
        /// collection is skipped (nothing is read, nothing is pruned), because
        /// the index file may come from a repo someone else authored.
        #[arg(long)]
        allow_external_paths: bool,
    },
    /// Diagnose config, index, model, and device issues
    Doctor,
    /// Benchmark embed throughput for the configured backend
    Bench {
        /// Number of benchmark rounds (default: 5)
        #[arg(short = 'n', long, default_value = "5")]
        rounds: usize,
    },
    /// Search quality evaluation: built-in fixtures, or your own index with --judgements
    Eval {
        /// Search mode: bm25 (default, no model), vec, hybrid
        #[arg(long, default_value = "bm25")]
        mode: String,
        /// Print per-query pass/fail breakdown
        #[arg(long)]
        verbose: bool,
        /// Score a judgement file against the existing index (read-only) instead of
        /// the built-in fixtures; reports nDCG@10, MRR@10, Recall@K, Hit@K and latency
        #[arg(long, value_name = "FILE")]
        judgements: Option<std::path::PathBuf>,
        /// Cutoff for Recall@K and Hit@K (default 10); needs --judgements
        #[arg(long, value_name = "K", requires = "judgements",
              value_parser = clap::value_parser!(u64).range(1..))]
        k: Option<u64>,
        /// Print the report as JSON; needs --judgements
        #[arg(long, requires = "judgements")]
        json: bool,
        /// Hybrid mode: skip the rerank stage; needs --judgements
        #[arg(long, requires = "judgements")]
        no_rerank: bool,
        /// Hybrid mode: skip query expansion; needs --judgements
        #[arg(long, requires = "judgements")]
        no_expand: bool,
    },
    /// Start the MCP server (stdio by default; --http for Streamable HTTP)
    Mcp {
        /// Serve over Streamable HTTP instead of stdio
        #[arg(long)]
        http: bool,
        /// HTTP port
        #[arg(long, default_value = "8181", env = "RQMD_MCP_PORT")]
        port: u16,
        /// HTTP bind host. A non-loopback value exposes this index's full-text
        /// and semantic search (and `get`, which returns file content) with no
        /// authentication to anything that can reach it — only use on a
        /// trusted network or container.
        #[arg(long, default_value = "127.0.0.1", env = "RQMD_MCP_HOST")]
        host: String,
        /// Required alongside a non-loopback --host: confirms you understand
        /// this exposes the index with no authentication to anything that can
        /// reach that host/port. Loopback hosts (127.0.0.1/localhost/::1)
        /// never need this.
        #[arg(long, env = "RQMD_MCP_ALLOW_NON_LOOPBACK")]
        allow_non_loopback: bool,
        /// Run as a background daemon (implies --http); daemonize and exit
        #[arg(long)]
        daemon: bool,
        /// Let `refresh: true` re-index a project-local `.rqmd/` index picked up
        /// implicitly. Without it only an explicit `--index-dir` or the global
        /// index is refreshed, because a project-local index can belong to a
        /// repo someone else authored.
        #[arg(long, conflicts_with = "no_refresh")]
        allow_refresh: bool,
        /// Answer `refresh: true` with a note instead of re-indexing, for any index.
        #[arg(long)]
        no_refresh: bool,
        /// Let `refresh: true` index a collection of a project-local `.rqmd/`
        /// index whose directory is outside the project directory. Separate from
        /// `--allow-refresh`, which does not imply it. A `--daemon` keeps this
        /// decision.
        #[arg(long)]
        allow_external_paths: bool,
        /// Set by `--daemon` for its child, which gets an explicit `--index-dir`
        /// and so cannot find the project directory itself.
        #[arg(long, hide = true)]
        external_root: Option<std::path::PathBuf>,
        #[command(subcommand)]
        action: Option<McpAction>,
    },
}

#[derive(Subcommand)]
pub enum McpAction {
    /// Show MCP daemon status (pid, health, uptime)
    Status,
    /// Stop the running MCP daemon
    Stop {
        /// If the daemon is still running after SIGTERM and the grace period, kill it with
        /// SIGKILL, but only after checking the process is the one recorded in the pidfile
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
pub enum VectorsCommand {
    /// Write the current vectors of the indexed documents to a bundle file
    Export {
        /// Bundle file to create; it must not exist yet
        file: std::path::PathBuf,
        /// Export only the documents of this collection
        #[arg(short = 'c', long)]
        collection: Option<String>,
    },
    /// Merge the vectors of a bundle into this index, without loading a model
    Import {
        /// Bundle file written by `rqmd vectors export`
        file: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
pub enum CollectionCommand {
    /// Add a directory as a collection
    Add {
        path: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        mask: Option<String>,
        /// Glob patterns to exclude from indexing (repeatable: --ignore '*.log' --ignore 'tmp/')
        #[arg(long = "ignore", value_name = "PATTERN")]
        ignore: Vec<String>,
        /// Also index dot-directories/files found INSIDE the tree (the collection
        /// root itself is never excluded just for starting with a dot).
        #[arg(long)]
        hidden: bool,
        /// Skip files matched by the `.gitignore` files inside the tree
        #[arg(long)]
        respect_gitignore: bool,
        /// Skip files larger than this many bytes (default 10485760, i.e. 10 MiB)
        #[arg(long, value_name = "BYTES")]
        max_file_bytes: Option<u64>,
    },
    /// List all collections
    #[command(alias = "ls")]
    List,
    /// Remove a collection
    #[command(alias = "rm")]
    Remove { name: String },
    /// Rename a collection
    #[command(alias = "mv")]
    Rename { old: String, new: String },
    /// Show collection details
    #[command(alias = "info")]
    Show { name: String },
    /// Set the pre-update command hook
    #[command(name = "update-cmd", alias = "set-update")]
    UpdateCmd { name: String, cmd: Option<String> },
    /// Include collection in default (unscoped) queries
    Include { name: String },
    /// Exclude collection from default (unscoped) queries
    Exclude { name: String },
    /// Change a collection's settings after `collection add`: the embed-exclusion
    /// rules. Excluded documents stay searchable by keyword and are never embedded
    Set {
        name: String,
        /// Keep documents whose collection-relative path matches this glob out of
        /// `rqmd embed` (repeatable; replaces the stored list; same syntax as --ignore)
        #[arg(long = "embed-ignore", value_name = "PATTERN")]
        embed_ignore: Vec<String>,
        /// Remove every stored --embed-ignore pattern
        #[arg(long, conflicts_with = "embed_ignore")]
        clear_embed_ignore: bool,
        /// Do not embed documents whose indexed text is larger than this many bytes
        #[arg(long, value_name = "BYTES", value_parser = clap::value_parser!(u64).range(1..))]
        embed_max_bytes: Option<u64>,
        /// Remove the stored --embed-max-bytes cap
        #[arg(long, conflicts_with = "embed_max_bytes")]
        clear_embed_max_bytes: bool,
    },
}

#[derive(Subcommand)]
pub enum ContextCommand {
    /// Add context for a path: `context add [path] <text>`.
    ///
    /// clap forbids an optional positional before a required one (an
    /// ambiguous shape it rejects with a debug-assert panic), so the two
    /// forms are captured as a bounded Vec and split in `context::run`:
    /// one arg is `<text>` (path defaults to `/`), two are `<path> <text>`.
    Add {
        #[arg(num_args = 1..=2, value_names = ["PATH_OR_TEXT", "TEXT"])]
        args: Vec<String>,
    },
    /// List all contexts
    List,
    /// Remove context for a path
    #[command(alias = "remove")]
    Rm { path: String },
    /// Check for paths missing context
    Check,
}

/// Convert a `Vec<String>` collected from repeatable `-c`/`--collection` flags
/// into the `Option<&[String]>` shape the rqmd-core query functions expect.
/// An empty vec (no `-c` passed at all) MUST become `None`, not `Some(&[])`:
/// `effective_collections` treats an explicit-but-empty list as "scoped to
/// nothing" (zero results), whereas `None` means "unscoped" — fall back to
/// the collections marked `include_by_default`. Losing this distinction would
/// silently turn "no -c flag" into "match zero collections".
fn collections_filter(v: &[String]) -> Option<&[String]> {
    if v.is_empty() { None } else { Some(v) }
}

fn main() -> std::process::ExitCode {
    exit::report(run())
}

fn run() -> Result<()> {
    let cli = Cli::parse();

    // SAFETY: single-threaded — this runs at the top of main() before any
    // thread or tokio runtime is spawned, so no concurrent env access exists.
    #[allow(unsafe_code)]
    unsafe {
        // Propagate CLI flags into env vars so BackendKind::from_env() picks them up.
        if let Some(b) = &cli.backend {
            std::env::set_var("RQMD_INFERENCE_BACKEND", b);
        }
        if let Some(ep) = &cli.ort_ep {
            std::env::set_var("RQMD_ORT_EP", ep);
        }
    }

    // Install a tracing subscriber.  Default behaviour mirrors qmd: native llama.cpp /
    // ggml logs are silent unless the user explicitly opts in via --verbose or RUST_LOG.
    //
    // Default filter (no --verbose, no RUST_LOG):
    //   warn,llama-cpp-2=error,ggml=error
    //
    // Rationale: benign WARNs from llama.cpp ("control-looking token", "n_ctx_seq <
    // n_ctx_train") have no actionable fix; hiding them keeps the output as clean as the
    // original TypeScript qmd.  ERROR-level messages from those crates still surface.
    // --verbose (or RUST_LOG) restores full output.
    let rust_log_set = std::env::var("RUST_LOG").is_ok();
    // SAFETY: single-threaded — still at the top of main(), before any
    // thread or tokio runtime is spawned, so no concurrent env access exists.
    #[allow(unsafe_code)]
    unsafe {
        if !rust_log_set {
            std::env::set_var(
                "RUST_LOG",
                if cli.verbose {
                    "debug"
                } else {
                    "warn,llama-cpp-2=error,ggml=error"
                },
            );
        }
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    if cli.verbose || rust_log_set {
        // SAFETY: still single-threaded at this point in main() startup.
        #[allow(unsafe_code)]
        unsafe {
            // Signal to library crates (e.g. rqmd-llm) that verbose mode is on so they
            // can adjust their own native-library log levels accordingly.
            std::env::set_var("RQMD_VERBOSE", "1");
        }
    }

    let (index_dir, index_source) = store::resolve_index_dir(cli.index_dir.as_deref())?;

    match cli.command {
        Commands::Query {
            query,
            scope,
            no_rerank,
            intent,
            no_expand,
            timeout,
            timeout_strict,
            cache,
            no_cache,
            timings,
        } => commands::query::run_query(
            &index_dir,
            &query,
            commands::query::QueryOptions {
                intent: intent.as_deref(),
                collections: collections_filter(&scope.collection),
                num: scope.num,
                per_file: scope.per_file,
                fmt: scope.format,
                no_rerank,
                full: scope.full,
                no_expand,
                timeout: timeout.map(std::time::Duration::from_secs),
                timeout_strict,
                recency: scope.recency.map(rqmd_core::Recency::new),
                cache: cache && !no_cache,
                timings,
            },
        ),
        Commands::Search { query, scope } => commands::query::run_search(
            &index_dir,
            &query,
            collections_filter(&scope.collection),
            scope.num,
            scope.search_options(),
            scope.format,
            scope.full,
        ),
        Commands::Vsearch { query, scope } => commands::query::run_vsearch(
            &index_dir,
            &query,
            collections_filter(&scope.collection),
            scope.num,
            scope.search_options(),
            scope.format,
            scope.full,
        ),
        Commands::Similar { path, num, format } => {
            commands::similar::run_similar(&index_dir, &path, num, format)
        }
        Commands::Get {
            path,
            max_lines,
            no_line_numbers,
            format,
        } => commands::get::run_get(&index_dir, &path, max_lines, no_line_numbers, format),
        Commands::MultiGet {
            pattern,
            collection,
            max_lines,
            format,
        } => commands::get::run_multi_get(
            &index_dir,
            &pattern,
            collections_filter(&collection),
            max_lines,
            format,
        ),
        Commands::Ls { path } => commands::get::run_ls(&index_dir, path.as_deref()),
        Commands::Collection(cmd) => commands::collection::run(
            &index_dir,
            cmd,
            store::project_root(index_source).as_deref(),
        ),
        Commands::Context(cmd) => commands::context::run(&index_dir, cmd),
        Commands::Vectors(VectorsCommand::Export { file, collection }) => {
            commands::vectors::run_export(&index_dir, &file, collection.as_deref())
        }
        Commands::Vectors(VectorsCommand::Import { file }) => {
            commands::vectors::run_import(&index_dir, &file)
        }
        Commands::Init => commands::index::run_init(),
        Commands::Status => {
            commands::index::run_status(&index_dir, store::project_root(index_source).as_deref())
        }
        Commands::Embed {
            collection,
            rebuild,
            cleanup,
            timeout,
            clear_cache,
        } => {
            if clear_cache {
                commands::index::run_clear_cache(&index_dir)
            } else if cleanup {
                commands::index::run_cleanup(&index_dir)
            } else {
                commands::index::run_embed(
                    &index_dir,
                    collection.as_deref(),
                    rebuild,
                    timeout.map(std::time::Duration::from_secs),
                )
            }
        }
        Commands::Unlock { force, yes } => commands::unlock::run_unlock(&index_dir, force, yes),
        Commands::Update {
            collection,
            exclude,
            run_hooks,
            full,
            allow_external_paths,
        } => commands::index::run_update(
            &index_dir,
            collection.as_deref(),
            &exclude,
            store::hooks_allowed(index_source, run_hooks),
            full,
            store::enforced_root(index_source, allow_external_paths).as_deref(),
        ),
        Commands::Watch {
            collection,
            interval,
            allow_external_paths,
        } => commands::watch::run_watch(
            &index_dir,
            collection.as_deref(),
            std::time::Duration::from_secs(interval),
            store::enforced_root(index_source, allow_external_paths),
        ),
        Commands::Doctor => {
            commands::index::run_doctor(&index_dir, store::project_root(index_source).as_deref())
        }
        Commands::Bench { rounds } => commands::bench::run_bench(&index_dir, rounds),
        Commands::Eval {
            mode,
            verbose,
            judgements: None,
            ..
        } => commands::eval::run_eval(&index_dir, &mode, verbose),
        Commands::Eval {
            mode,
            verbose,
            judgements: Some(judgements),
            k,
            json,
            no_rerank,
            no_expand,
        } => commands::eval_judgements::run_eval_judgements(
            &index_dir,
            &commands::eval_judgements::JudgementEval {
                judgements: &judgements,
                mode: &mode,
                k: k.map_or(10, |k| usize::try_from(k).unwrap_or(usize::MAX)),
                json,
                verbose,
                no_rerank,
                no_expand,
            },
        ),
        Commands::Mcp {
            http,
            port,
            host,
            allow_non_loopback,
            daemon,
            allow_refresh,
            no_refresh,
            allow_external_paths,
            external_root,
            action,
        } => match action {
            Some(McpAction::Status) => commands::mcp::run_mcp_status(&index_dir),
            Some(McpAction::Stop { force }) => commands::mcp::run_mcp_stop(&index_dir, force),
            None => commands::mcp::run_mcp(
                &index_dir,
                http || daemon,
                &host,
                port,
                daemon,
                allow_non_loopback,
                !no_refresh && store::refresh_allowed(index_source, allow_refresh),
                if allow_external_paths {
                    None
                } else {
                    external_root.or_else(|| store::project_root(index_source))
                },
                allow_external_paths,
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embed_cleanup_conflicts_with_rebuild_and_collection() {
        assert!(
            Cli::try_parse_from(["rqmd", "embed", "--cleanup", "--rebuild"]).is_err(),
            "--cleanup --rebuild must fail at parse time"
        );
        assert!(
            Cli::try_parse_from(["rqmd", "embed", "--cleanup", "-c", "foo"]).is_err(),
            "--cleanup -c foo must fail at parse time"
        );
        assert!(
            Cli::try_parse_from(["rqmd", "embed", "--cleanup"]).is_ok(),
            "--cleanup alone must parse"
        );
    }

    #[test]
    fn embed_clear_cache_stands_alone() {
        for other in [
            &["--rebuild"][..],
            &["--cleanup"],
            &["-c", "foo"],
            &["--timeout", "5"],
        ] {
            let mut args = vec!["rqmd", "embed", "--clear-cache"];
            args.extend_from_slice(other);
            assert!(Cli::try_parse_from(&args).is_err(), "{args:?} must fail");
        }
        assert!(Cli::try_parse_from(["rqmd", "embed", "--clear-cache"]).is_ok());
    }

    #[test]
    fn query_cache_is_off_unless_asked_and_no_cache_wins() {
        let cache_of = |args: &[&str]| match Cli::try_parse_from(args).unwrap().command {
            Commands::Query {
                cache, no_cache, ..
            } => cache && !no_cache,
            _ => unreachable!(),
        };
        assert!(!cache_of(&["rqmd", "query", "q"]));
        assert!(cache_of(&["rqmd", "query", "q", "--cache"]));
        assert!(!cache_of(&["rqmd", "query", "q", "--cache", "--no-cache"]));
        assert!(!cache_of(&["rqmd", "query", "q", "--no-cache"]));
    }
}
