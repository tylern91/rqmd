//! Background model download at server start.
//!
//! The first `query` otherwise downloads the models inside the tool's
//! deadline. This only fills the hub cache; nothing is loaded into memory, and
//! the lazy path in `RqmdServer::ml` still downloads on demand if this failed.

use std::future::Future;

use rqmd_llm::BackendKind;

/// Set to `1` or `true` to skip the background download.
pub(crate) const NO_PREFETCH_ENV: &str = "RQMD_NO_MODEL_PREFETCH";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    OptedOut,
    NotNeeded,
    Downloaded,
    Failed,
}

fn opted_out() -> bool {
    std::env::var(NO_PREFETCH_ENV)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Decide and run one prefetch. `needed` and `download` are parameters so the
/// policy is testable without a network or a model cache.
pub(crate) async fn run<D, Fut>(
    opted_out: bool,
    needed: impl FnOnce() -> bool,
    download: D,
) -> Outcome
where
    D: FnOnce() -> Fut,
    Fut: Future<Output = anyhow::Result<()>>,
{
    if opted_out {
        return Outcome::OptedOut;
    }
    if !needed() {
        return Outcome::NotNeeded;
    }
    eprintln!("[rqmd-mcp] Downloading models in the background...");
    match download().await {
        Ok(()) => {
            eprintln!("[rqmd-mcp] Model download finished.");
            Outcome::Downloaded
        }
        Err(e) => {
            eprintln!(
                "[rqmd-mcp] Background model download failed (will retry on first query): {e:#}"
            );
            Outcome::Failed
        }
    }
}

/// Run `run` on the runtime and return at once, so server startup never waits
/// on a download.
pub(crate) fn spawn_with<D, Fut>(
    opted_out: bool,
    needed: impl FnOnce() -> bool + Send + 'static,
    download: D,
) -> tokio::task::JoinHandle<Outcome>
where
    D: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
{
    tokio::spawn(run(opted_out, needed, download))
}

pub(crate) fn spawn() -> tokio::task::JoinHandle<Outcome> {
    let kind = BackendKind::from_env();
    let download_kind = BackendKind::from_env();
    spawn_with(
        opted_out(),
        move || rqmd_llm::prefetch_needed(&kind),
        move || async move { rqmd_llm::prefetch_models(&download_kind).await },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn counter() -> (Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let c = Arc::new(AtomicUsize::new(0));
        (c.clone(), c)
    }

    #[tokio::test]
    async fn downloads_without_any_tool_call() {
        let (seen, c) = counter();
        let out = run(
            false,
            || true,
            || async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert_eq!(out, Outcome::Downloaded);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn opt_out_starts_no_download() {
        let (seen, c) = counter();
        let out = run(
            true,
            || true,
            || async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert_eq!(out, Outcome::OptedOut);
        assert_eq!(seen.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn offline_or_cached_starts_no_download() {
        let (seen, c) = counter();
        let out = run(
            false,
            || false,
            || async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert_eq!(out, Outcome::NotNeeded);
        assert_eq!(seen.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn failure_is_tolerated() {
        let out = run(false, || true, || async { anyhow::bail!("network down") }).await;
        assert_eq!(out, Outcome::Failed);
    }

    #[test]
    #[allow(unsafe_code)]
    fn opt_out_env_values() {
        // Parsing is exercised through the real env reader in one test to
        // avoid racing other tests on the process environment.
        // SAFETY: no other test touches NO_PREFETCH_ENV, but `set_var` still races
        // with environment reads on other test threads; rqmd-mcp has no
        // `serial_test` dev-dependency, so the residual risk is accepted in tests.
        unsafe {
            std::env::remove_var(NO_PREFETCH_ENV);
            assert!(!opted_out());
            std::env::set_var(NO_PREFETCH_ENV, "1");
            assert!(opted_out());
            std::env::set_var(NO_PREFETCH_ENV, "0");
            assert!(!opted_out());
            std::env::remove_var(NO_PREFETCH_ENV);
        }
    }

    #[tokio::test]
    async fn spawn_with_returns_while_download_is_still_running() {
        // A download that never finishes must not hold the caller: the server
        // keeps answering while models are still downloading.
        let started = Arc::new(AtomicUsize::new(0));
        let s = started.clone();
        let handle = spawn_with(
            false,
            || true,
            move || async move {
                s.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<anyhow::Result<()>>().await
            },
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(started.load(Ordering::SeqCst), 1, "download never started");
        assert!(!handle.is_finished());
        handle.abort();
    }

    #[tokio::test]
    async fn failure_leaves_no_state_so_a_later_download_still_runs() {
        // The lazy path in `RqmdServer::ml` downloads on its own; a failed
        // prefetch must not latch anything that stops a later attempt.
        let (seen, c) = counter();
        let first = run(false, || true, || async { anyhow::bail!("network down") }).await;
        assert_eq!(first, Outcome::Failed);
        let second = run(
            false,
            || true,
            || async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
        assert_eq!(second, Outcome::Downloaded);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
    }
}
