use anyhow::{Context, Result, bail};
use rqmd_mcp::RqmdServer;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::refresh;
use crate::{daemon, store};

#[allow(clippy::too_many_arguments)]
pub fn run_mcp(
    index_dir: &Path,
    http: bool,
    host: &str,
    port: u16,
    is_daemon: bool,
    allow_non_loopback: bool,
    refresh_allowed: bool,
    project_root: Option<PathBuf>,
    allow_external_paths: bool,
) -> Result<()> {
    if http && !daemon::is_loopback(host) && !allow_non_loopback {
        bail!(
            "refusing to bind the MCP server to non-loopback host {host}: this exposes the \
             index's full-text and semantic search — including `get`, which returns arbitrary \
             indexed file content — with no authentication to anything that can reach \
             {}.\n\nIf this is intentional (e.g. a trusted network or container), \
             pass --allow-non-loopback (or set RQMD_MCP_ALLOW_NON_LOOPBACK=1).",
            rqmd_mcp::host_port(host, port)
        );
    }

    // Checked here so a bad value fails the launch itself, not a detached child.
    let idle_exit = if http {
        rqmd_mcp::idle_exit_from_env()?
    } else {
        None
    };

    if is_daemon {
        return spawn_daemon(
            index_dir,
            host,
            port,
            allow_non_loopback,
            refresh_allowed,
            project_root.as_deref(),
            allow_external_paths,
        );
    }

    if !http {
        eprintln!("Initialising RQMD MCP server...");
        let server = build_server(index_dir, refresh_allowed, project_root)?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        return rt.block_on(rqmd_mcp::run_stdio(server));
    }

    if let Some(existing) = daemon::read_pidfile(index_dir) {
        let identity = daemon::verify_identity(index_dir, &existing);
        if let Some(why) = daemon::live_owner_refusal(&existing, &identity) {
            bail!("cannot start MCP server: {why}");
        }
    }

    daemon::check_port_free(host, port).context("cannot start MCP server")?;

    eprintln!("Initialising RQMD MCP server...");
    let server = build_server(index_dir, refresh_allowed, project_root)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let index_dir_owned = index_dir.to_path_buf();
    let host_owned = host.to_string();
    let pid = std::process::id();
    // The pidfile belongs to this process only once it has been written; a failed
    // bind leaves whatever is there to its owner.
    let wrote_pidfile = std::cell::Cell::new(false);
    let result = rt.block_on(rqmd_mcp::run_http(server, host, port, idle_exit, || {
        daemon::write_pidfile(&index_dir_owned, pid, &host_owned, port)?;
        wrote_pidfile.set(true);
        Ok(())
    }));
    if wrote_pidfile.get() {
        daemon::remove_pidfile(index_dir);
    }
    result
}

/// The server, with a refresher only when `refresh_allowed`; without one a
/// `refresh: true` call is answered with a note and the index is not touched.
fn build_server(
    index_dir: &Path,
    refresh_allowed: bool,
    project_root: Option<PathBuf>,
) -> Result<RqmdServer> {
    if !store::index_exists(index_dir) {
        // The server still starts and creates nothing; each tool gives the
        // same answer until an index exists.
        let no_index = store::NoIndex {
            dir: index_dir.to_path_buf(),
        };
        eprintln!("rqmd: {no_index}");
    }
    let server =
        RqmdServer::new(index_dir.to_path_buf()).context("failed to create RQMD server")?;
    if refresh_allowed {
        return Ok(server.with_refresher(refresh::refresher(project_root)));
    }
    eprintln!(
        "refresh is off for this index; pass --allow-refresh to enable it for a project-local index"
    );
    Ok(server)
}

pub fn run_mcp_status(index_dir: &Path) -> Result<()> {
    daemon::status_daemon(index_dir)
}

pub fn run_mcp_stop(index_dir: &Path, force: bool) -> Result<()> {
    daemon::stop_daemon(index_dir, force)
}

#[allow(unsafe_code)]
fn spawn_daemon(
    index_dir: &Path,
    host: &str,
    port: u16,
    allow_non_loopback: bool,
    refresh_allowed: bool,
    project_root: Option<&Path>,
    allow_external_paths: bool,
) -> Result<()> {
    std::fs::create_dir_all(index_dir)
        .with_context(|| format!("failed to create index dir at {}", index_dir.display()))?;

    if let Some(existing) = daemon::read_pidfile(index_dir) {
        match daemon::verify_identity(index_dir, &existing) {
            daemon::Identity::Confirmed(_) => bail!(
                "rqmd MCP daemon already running (pid {}) on http://{} — run `rqmd mcp stop` first",
                existing.pid,
                rqmd_mcp::host_port(&existing.host, existing.port)
            ),
            daemon::Identity::Foreign(health) => bail!(
                "{} is already in use by a different process (pid {}) — pick a different --port",
                rqmd_mcp::host_port(&existing.host, existing.port),
                health.pid
            ),
            daemon::Identity::AliveUnresponsive => bail!(
                "rqmd MCP daemon (pid {}) is running but not answering on http://{} — run \
                 `rqmd mcp stop` first (add `--force` if it will not exit)",
                existing.pid,
                rqmd_mcp::host_port(&existing.host, existing.port)
            ),
            daemon::Identity::AliveUnverified(why) => bail!(
                "pid {} from the MCP daemon pidfile is running but not answering on http://{}, \
                 and {why} — if it is the daemon, stop it yourself; if not, delete {}",
                existing.pid,
                rqmd_mcp::host_port(&existing.host, existing.port),
                daemon::pidfile_path(index_dir).display()
            ),
            daemon::Identity::Stale => daemon::remove_pidfile(index_dir),
        }
    }

    daemon::check_port_free(host, port).context("cannot start daemon")?;

    let exe = std::env::current_exe().context("cannot locate current executable")?;
    let log_path = daemon::log_path(index_dir);
    let log_out =
        daemon::open_for_write_no_follow(&log_path).context("failed to create daemon log file")?;
    let log_err = log_out
        .try_clone()
        .context("failed to clone daemon log handle")?;

    let mut cmd = std::process::Command::new(exe);
    cmd.args([
        "--index-dir",
        &index_dir.to_string_lossy(),
        "mcp",
        "--http",
        "--host",
        host,
        "--port",
        &port.to_string(),
    ]);
    if allow_non_loopback {
        cmd.arg("--allow-non-loopback");
    }
    // The child gets an explicit `--index-dir`, which would count as trusted,
    // so the parent's decision is passed on rather than recomputed.
    if !refresh_allowed {
        cmd.arg("--no-refresh");
    }
    // Likewise the child cannot find the project directory, which the
    // outside-the-project skip needs; with `--allow-external-paths` there is
    // nothing to skip, and the child is told so.
    if let Some(root) = project_root {
        cmd.arg("--external-root").arg(root);
    }
    if allow_external_paths {
        cmd.arg("--allow-external-paths");
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(log_out)
        .stderr(log_err);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Detach into its own session so it isn't tied to this process's
        // controlling terminal/process group — otherwise it's a plain orphan
        // that a terminal-closing SIGHUP can still reach.
        // SAFETY: the closure runs in the forked child before exec and calls only
        // `setsid`, which is async-signal-safe, allocates nothing and takes no locks.
        unsafe {
            cmd.pre_exec(|| {
                // A failure aborts the spawn, since a child still tied to this
                // terminal's session is not the detached daemon the caller expects.
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    let mut child = cmd
        .spawn()
        .context("failed to start background MCP server")?;
    let pid = child.id();

    match daemon::wait_for_health(host, port, pid, Duration::from_secs(5)) {
        Ok(()) => {
            // The daemon writes its own pidfile once its listener is bound
            // (see run_http's `on_bound` hook) — we only read/report here,
            // so there is a single writer for the file's whole lifecycle.
            eprintln!(
                "rqmd MCP daemon started (pid {pid}) on http://{}",
                rqmd_mcp::host_port(host, port)
            );
            Ok(())
        }
        Err(e) => {
            // Health check timed out — the child may still be alive (e.g.
            // stuck loading a large model past the check budget). Leaving it
            // running here would orphan it: we already told the user launch
            // failed, but the child would keep going, bind the port, and
            // write a pidfile with nothing tracking it. Kill and reap it
            // before reporting failure.
            let _ = child.kill();
            let _ = child.wait();
            let tail = daemon::tail_log(index_dir, 20);
            bail!(
                "daemon failed to become healthy within 5s: {e}\n\n--- last 20 lines of {} ---\n{tail}",
                log_path.display()
            );
        }
    }
}
