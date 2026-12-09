//! Single-flight helper: concurrent callers share the result of one running call.

use crate::Result;
use std::future::Future;
use std::sync::Mutex;

pub(crate) struct SingleFlight<T: Clone> {
    lock: tokio::sync::Mutex<()>,
    /// Generation of the last completed `run` and its result.
    done: Mutex<(u64, Option<Result<T>>)>,
}

impl<T: Clone> SingleFlight<T> {
    pub fn new() -> Self {
        SingleFlight {
            lock: tokio::sync::Mutex::new(()),
            done: Mutex::new((0, None)),
        }
    }

    /// Runs `f` unless another `run` completed while this caller waited for the lock: then
    /// that run's result (or a clone of its error) is returned. A cancelled owner publishes
    /// nothing, so the next waiter runs its own `f`.
    pub async fn run<F, Fut>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let seen = self.done.lock().unwrap().0;
        let _guard = self.lock.lock().await;
        if let (gen_, Some(r)) = &*self.done.lock().unwrap()
            && *gen_ != seen
        {
            return r.clone();
        }
        let r = f().await;
        // Under the lock nobody could have advanced the generation: seen + 1 == gen + 1.
        *self.done.lock().unwrap() = (seen + 1, Some(r.clone()));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Duration;

    #[tokio::test]
    async fn sequential_runs_each_execute() {
        let sf = SingleFlight::<u32>::new();
        assert_eq!(sf.run(|| async { Ok(1) }).await.unwrap(), 1);
        assert_eq!(sf.run(|| async { Ok(2) }).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn waiters_share_result() {
        let sf = Arc::new(SingleFlight::<u32>::new());
        let n = Arc::new(AtomicUsize::new(0));
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let (sf, n) = (sf.clone(), n.clone());
                tokio::spawn(async move {
                    sf.run(|| async {
                        n.fetch_add(1, SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        Err(Error::Usage("e".into()))
                    })
                    .await
                })
            })
            .collect();
        for h in hs {
            assert!(h.await.unwrap().is_err());
        }
        assert_eq!(n.load(SeqCst), 1);
    }
}
