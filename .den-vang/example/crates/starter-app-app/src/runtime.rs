//! Bridge between GPUI's main-thread executor and a dedicated Tokio runtime
//! for non-blocking I/O and background work.

use std::future::Future;
use std::sync::OnceLock;

use starter_app_core::{Error, Result};
use tokio::runtime::Runtime;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

fn runtime() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("starter-app-io")
            .enable_all()
            .build()
            .expect("failed to start the Tokio runtime")
    })
}

/// Run `future` on the Tokio runtime and await its result from anywhere.
#[allow(dead_code)]
pub async fn run<F, T>(future: F) -> Result<T>
where
    F: Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    runtime()
        .spawn(future)
        .await
        .unwrap_or_else(|e| Err(Error::Background(format!("background task failed: {e}"))))
}

/// Run blocking work (file I/O, etc.) on the Tokio blocking pool.
#[allow(dead_code)]
pub async fn blocking<F, T>(f: F) -> Result<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    run(async move {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| Error::Background(format!("background task failed: {e}")))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{blocking, run};
    use starter_app_core::Error;

    #[test]
    fn a_panic_becomes_an_error() {
        let ok = futures::executor::block_on(run(async { Ok::<_, Error>(42) }));
        assert_eq!(ok.unwrap(), 42);

        let block_ok = futures::executor::block_on(blocking(|| 7));
        assert_eq!(block_ok.unwrap(), 7);

        let panicked = futures::executor::block_on(run(async {
            if true {
                panic!("boom in async task");
            }
            Ok::<_, Error>(())
        }));
        assert!(
            matches!(panicked, Err(Error::Background(_))),
            "expected Background error, got {panicked:?}"
        );

        let block_panicked = futures::executor::block_on(blocking(|| -> i32 {
            panic!("boom in blocking task");
        }));
        assert!(
            matches!(block_panicked, Err(Error::Background(_))),
            "expected Background error, got {block_panicked:?}"
        );
    }
}
