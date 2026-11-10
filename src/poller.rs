// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Pollers: tokio tasks that query the sources and write to SQLite.
//!
//! Each poller runs until it is asked to stop through a [`Stop`] signal. [`Pollers`] supervises them: a poller
//! that ends on its own (a panic or a return) means the data on screen would silently stop updating, so the
//! process treats it as fatal.

use crate::{db::Db, repo, zt::central::CentralClient};
use std::{collections::HashMap, fmt, future::Future, time::Duration};
use tokio::{
    sync::watch,
    task::{Id, JoinSet},
    time::{Interval, MissedTickBehavior, interval},
};

pub const SOURCE_CENTRAL: &str = "central";

/// Saves the outcome of a query as the state the interface shows. If that fails the state on screen goes stale,
/// so the failure is logged (the query result itself is still returned to the caller).
async fn record(db: &Db, source: &'static str, now: i64, result: &Result<usize, String>) {
    if let Err(e) = repo::record_poll(db, source, now, result.as_ref().map(|_| ()).map_err(Clone::clone)).await {
        tracing::error!(source, error = %e, "could not record the poll state");
    }
}

/// One query to Central. The error is a stable code (no headers or secrets), which the interface translates.
pub async fn poll_central_once(db: &Db, client: &CentralClient, network_id: &str) -> Result<usize, String> {
    let now = repo::now();
    let result = async {
        let members = client.list_members(network_id).await.map_err(|e| e.code())?;
        let n = members.len();
        repo::upsert_members(db, members, now).await.map_err(|_| "db".to_string())?;
        Ok::<usize, String>(n)
    }
    .await;
    record(db, SOURCE_CENTRAL, now, &result).await;
    result
}

/// Queries Central every `every`, until `stop` fires.
pub async fn run_central(db: Db, client: CentralClient, network_id: String, every: Duration, mut stop: Stop) {
    let mut tick = ticker(every);
    loop {
        tokio::select! {
            biased;
            _ = stopped(&mut stop) => return,
            _ = central_round(&db, &client, &network_id, &mut tick) => {}
        }
    }
}

async fn central_round(db: &Db, client: &CentralClient, network_id: &str, tick: &mut Interval) {
    tick.tick().await;
    match poll_central_once(db, client, network_id).await {
        Ok(n) => tracing::info!(nodes = n, "Central query succeeded"),
        Err(e) => tracing::warn!(code = %e, "Central query failed"),
    }
}

fn ticker(every: Duration) -> Interval {
    let mut tick = interval(every);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tick
}

/// Signal that tells the pollers to stop: it fires when the value becomes `true` or the sender is gone.
pub type Stop = watch::Receiver<bool>;

async fn stopped(stop: &mut Stop) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// Why a poller ended without being asked to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollerEnded {
    pub name: &'static str,
    /// `"returned"` or `"panicked"`; the panic message itself is already printed by the panic hook.
    pub cause: &'static str,
}

impl fmt::Display for PollerEnded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the {} poller {}", self.name, self.cause)
    }
}

/// The poller tasks of the process, with the signal that stops them.
pub struct Pollers {
    tasks: JoinSet<()>,
    names: HashMap<Id, &'static str>,
    stop: watch::Sender<bool>,
}

impl Default for Pollers {
    fn default() -> Self {
        Pollers { tasks: JoinSet::new(), names: HashMap::new(), stop: watch::Sender::new(false) }
    }
}

impl Pollers {
    /// A new stop signal for a poller.
    pub fn stop_signal(&self) -> Stop {
        self.stop.subscribe()
    }

    /// Starts a poller. `task` must only end when its [`Stop`] signal fires.
    pub fn spawn(&mut self, name: &'static str, task: impl Future<Output = ()> + Send + 'static) {
        let id = self.tasks.spawn(task).id();
        self.names.insert(id, name);
    }

    /// Waits until a poller ends, which is always a failure while they have not been asked to stop.
    /// Never resolves when there are no pollers.
    pub async fn ended(&mut self) -> PollerEnded {
        let (id, cause) = match self.tasks.join_next_with_id().await {
            Some(Ok((id, ()))) => (id, "returned"),
            Some(Err(e)) => (e.id(), if e.is_panic() { "panicked" } else { "was cancelled" }),
            None => std::future::pending().await,
        };
        PollerEnded { name: self.names.remove(&id).unwrap_or("unknown"), cause }
    }

    /// Asks every poller to stop and waits for them for at most `grace`; the ones still running then are
    /// aborted. Returns whether all of them stopped in time.
    pub async fn shutdown(mut self, grace: Duration) -> bool {
        self.stop.send_replace(true);
        let in_time = tokio::time::timeout(grace, async { while self.tasks.join_next().await.is_some() {} }).await.is_ok();
        self.tasks.shutdown().await;
        in_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_supervisor_reports_a_poller_that_ends_or_panics() {
        let mut pollers = Pollers::default();
        pollers.spawn("quitter", async {});
        assert_eq!(pollers.ended().await, PollerEnded { name: "quitter", cause: "returned" });
        pollers.spawn("crasher", async { panic!("poller bug") });
        let ended = pollers.ended().await;
        assert_eq!(ended, PollerEnded { name: "crasher", cause: "panicked" });
        assert_eq!(ended.to_string(), "the crasher poller panicked");
        // With no pollers left, `ended` never resolves.
        assert!(tokio::time::timeout(Duration::from_millis(50), pollers.ended()).await.is_err());
    }

    #[tokio::test]
    async fn shutdown_waits_for_the_pollers_and_aborts_the_stuck_ones() {
        let mut pollers = Pollers::default();
        let mut stop = pollers.stop_signal();
        pollers.spawn("polite", async move { stopped(&mut stop).await });
        assert!(pollers.shutdown(Duration::from_secs(5)).await, "a poller that obeys the signal stops in time");

        let mut pollers = Pollers::default();
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = finished.clone();
        pollers.spawn("stuck", async move {
            std::future::pending::<()>().await;
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        assert!(!pollers.shutdown(Duration::from_millis(50)).await, "a stuck poller is reported");
        assert!(!finished.load(std::sync::atomic::Ordering::SeqCst));
    }
}
