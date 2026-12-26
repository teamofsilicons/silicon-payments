//! What lets several identical copies of this server run side by side, and any of them stop at any moment.
//! Nothing here moves money. Every step that takes money or sends something also holds a claim of its own in the
//! database (src/worker.rs), so it happens once even when everything here fails.
use super::*;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

/// From the moment a copy is asked to stop until it is gone. Kubernetes kills it a few seconds later.
pub const STOP_WITHIN: Duration = Duration::from_secs(24);
const ROOM: u32 = 1 << 20;

/// Whether this copy is stopping, and what is still running in it.
#[derive(Clone)]
pub struct Life {
    stopping: watch::Sender<bool>,
    running: Arc<Semaphore>,
}
impl Life {
    pub fn new() -> Self {
        Self {
            stopping: watch::Sender::new(false),
            running: Arc::new(Semaphore::new(ROOM as usize)),
        }
    }
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }
    pub fn stopping(&self) -> bool {
        *self.stopping.borrow()
    }
    pub async fn stopped(&self) {
        let _ = self
            .stopping
            .subscribe()
            .wait_for(|stopping| *stopping)
            .await;
    }
    /// A copy that stops waits for everything that holds one of these.
    pub fn running(&self) -> Option<OwnedSemaphorePermit> {
        self.running.clone().try_acquire_owned().ok()
    }
    /// On its own task, so a caller that hangs up never leaves it half done.
    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        let running = self.running();
        tokio::spawn(async move {
            let _running = running;
            work.await
        })
    }
    pub async fn finished(&self) {
        let _ = self.running.acquire_many(ROOM).await;
    }
    pub fn quiet(&self) -> bool {
        self.running.available_permits() == ROOM as usize
    }
}

pub struct Lease {
    name: String,
    holder: String,
}
impl App {
    /// Of all copies, the one that gets the lease does the work. It holds no database connection meanwhile, and the
    /// database's clock counts, so copies whose clocks differ agree.
    pub async fn lease(&self, name: &str, seconds: i64) -> Result<Option<Lease>> {
        let lease = Lease {
            name: name.to_owned(),
            holder: random(),
        };
        let mine = sqlx::query(
            "INSERT INTO leases(name,holder,until) VALUES($1,$2,extract(epoch FROM clock_timestamp())::bigint+$3) \
             ON CONFLICT(name) DO UPDATE SET holder=$2,until=EXCLUDED.until WHERE leases.until<=extract(epoch FROM clock_timestamp())::bigint",
        )
        .bind(&lease.name)
        .bind(&lease.holder)
        .bind(seconds)
        .execute(&self.db)
        .await?
        .rows_affected()
            > 0;
        Ok(mine.then_some(lease))
    }
    /// Not given back, for whatever reason, it runs out by itself.
    pub async fn give_back(&self, lease: Lease) {
        let _ = sqlx::query("DELETE FROM leases WHERE name=$1 AND holder=$2")
            .bind(&lease.name)
            .bind(&lease.holder)
            .execute(&self.db)
            .await;
    }
}

/// Writes down what is already done: a payment that was made, an email that was sent. Not written down it would be
/// done again, or look unfinished for ever, so a database that is busy or away for a moment is asked again.
pub async fn write_down<F, W>(write: F) -> Result<()>
where
    F: Fn() -> W,
    W: Future<Output = sqlx::Result<sqlx::postgres::PgQueryResult>>,
{
    for wait in [1, 2, 4] {
        match write().await {
            Ok(_) => return Ok(()),
            Err(e) => {
                tracing::warn!(error=%e, "What was done could not be written down yet; trying again")
            }
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
    write().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_copy_waits_for_what_runs_in_it() {
        let life = Life::new();
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let work = life.spawn(async move { wait.await.is_ok() });
        assert!(!life.stopping() && !life.quiet());
        life.stop();
        life.stopped().await;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), life.finished())
                .await
                .is_err()
        );
        go.send(()).unwrap();
        life.finished().await;
        assert!(work.await.unwrap() && life.quiet());
    }
}
