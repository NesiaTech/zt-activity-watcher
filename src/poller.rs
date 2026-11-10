// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Pollers: tokio tasks that query the sources and write to SQLite.
//!
//! Each poller runs until it is asked to stop through a [`Stop`] signal. [`Pollers`] supervises them: a poller
//! that ends on its own (a panic or a return) means the data on screen would silently stop updating, so the
//! process treats it as fatal.

use crate::{
    config::LocalAuth,
    db::Db,
    domain::is_device_id,
    repo,
    secret::Secret,
    zt::{ClientError, central::CentralClient, local::LocalClient},
};
use std::{collections::HashMap, fmt, future::Future, time::Duration};
use tokio::{
    sync::watch,
    task::{Id, JoinSet},
    time::{Interval, MissedTickBehavior, interval},
};

pub const SOURCE_CENTRAL: &str = "central";
pub const SOURCE_LOCAL: &str = "local";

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

/// Observations older than this instant are deleted. `None` when the subtraction does not fit, which never
/// cuts the history (a cutoff in the future would delete all of it).
pub fn retention_cutoff(now: i64, retention: Duration) -> Option<i64> {
    now.checked_sub(i64::try_from(retention.as_secs()).ok()?)
}

/// Queries Central every `every` and prunes the history, until `stop` fires.
pub async fn run_central(db: Db, client: CentralClient, network_id: String, every: Duration, retention: Duration, mut stop: Stop) {
    let mut tick = ticker(every);
    loop {
        tokio::select! {
            biased;
            _ = stopped(&mut stop) => return,
            _ = central_round(&db, &client, &network_id, &mut tick, retention) => {}
        }
    }
}

async fn central_round(db: &Db, client: &CentralClient, network_id: &str, tick: &mut Interval, retention: Duration) {
    tick.tick().await;
    match poll_central_once(db, client, network_id).await {
        Ok(n) => tracing::info!(nodes = n, "Central query succeeded"),
        Err(e) => tracing::warn!(code = %e, "Central query failed"),
    }
    let Some(cutoff) = retention_cutoff(repo::now(), retention) else {
        tracing::warn!("history cleanup skipped: the retention period is out of range");
        return;
    };
    match repo::prune_observations(db, cutoff).await {
        Ok(n) if n > 0 => tracing::info!(deleted = n, "history cleanup"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "could not clean up history"),
    }
}

fn ticker(every: Duration) -> Interval {
    let mut tick = interval(every);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tick
}

/// Reads the local token at runtime. The error never includes its content.
async fn local_token(auth: &LocalAuth) -> Result<Secret, String> {
    match auth {
        LocalAuth::Env(s) => Ok(s.clone()),
        LocalAuth::File(p) => {
            // Only a regular file, or a link to one, is read. Opening or reading a FIFO or a device can block
            // for ever, and that blocked read would hold a thread that the shutdown of the runtime waits for.
            // `metadata` follows links and does not open the file.
            match tokio::fs::metadata(p).await {
                Ok(m) if !m.is_file() => return Err("token_not_a_file".into()),
                Ok(_) => {}
                Err(e) => return Err(format!("token_unreadable:{:?}", e.kind())),
            }
            match tokio::fs::read_to_string(p).await {
                Ok(s) if !s.trim().is_empty() => Ok(Secret::new(s.trim().to_string())),
                Ok(_) => Err("token_empty".into()),
                Err(e) => Err(format!("token_unreadable:{:?}", e.kind())),
            }
        }
    }
}

/// One query to the local zerotier-one. Any failure is recorded as state and does not affect the rest of the app.
pub async fn poll_local_once(db: &Db, client: &LocalClient, auth: &LocalAuth) -> Result<usize, String> {
    let now = repo::now();
    let result = async {
        let token = local_token(auth).await?;
        let status = client.status(&token).await.map_err(|e| match e {
            ClientError::Status(401) | ClientError::Status(403) => "unauthorized_local".to_string(),
            e => e.code(),
        })?;
        let peers = client.peers(&token).await.map_err(|e| e.code())?;
        let seen: Vec<_> = peers.iter().filter(|p| is_device_id(&p.address)).map(|p| (p.address.clone(), p.last_receive_secs())).collect();
        let n = seen.len();
        let links: Vec<_> = peers
            .iter()
            .filter(|p| is_device_id(&p.address) && p.is_network_peer())
            .map(|p| repo::LocalLink {
                device_id: p.address.clone(),
                direct: p.is_direct(),
                latency_ms: p.latency_ms(),
                last_receive: p.last_receive_secs(),
            })
            .collect();
        let node = Some(status.address.clone()).filter(|a| is_device_id(a));
        repo::store_local_poll(db, node, seen, links, now).await.map_err(|_| "db".to_string())?;
        Ok::<usize, String>(n)
    }
    .await;
    record(db, SOURCE_LOCAL, now, &result).await;
    result
}

/// Queries the local zerotier-one every `every`, until `stop` fires.
pub async fn run_local(db: Db, client: LocalClient, auth: LocalAuth, every: Duration, mut stop: Stop) {
    let mut tick = ticker(every);
    let mut last_err: Option<String> = None;
    loop {
        tokio::select! {
            biased;
            _ = stopped(&mut stop) => return,
            _ = local_round(&db, &client, &auth, &mut tick, &mut last_err) => {}
        }
    }
}

async fn local_round(db: &Db, client: &LocalClient, auth: &LocalAuth, tick: &mut Interval, last_err: &mut Option<String>) {
    tick.tick().await;
    match poll_local_once(db, client, auth).await {
        Ok(n) => {
            *last_err = None;
            tracing::info!(peers = n, "local zerotier-one query succeeded");
        }
        // Only logged when the error changes, so the log does not fill up if the service does not exist.
        Err(e) if last_err.as_deref() != Some(&e) => {
            tracing::warn!(code = %e, "local zerotier-one unavailable (the column will show n/a)");
            *last_err = Some(e);
        }
        Err(_) => {}
    }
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
    use std::sync::{Arc, Mutex};

    /// Log lines written while `f` runs on this thread.
    async fn captured_logs<F: std::future::Future<Output = ()>>(f: F) -> String {
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).finish();
        {
            let _guard = tracing::subscriber::set_default(subscriber);
            f.await;
        }
        String::from_utf8(buf.0.lock().unwrap().clone()).unwrap()
    }

    #[tokio::test]
    async fn a_poller_stops_when_asked_to() {
        let db = crate::db::open_memory().await.unwrap();
        let (stop_tx, stop) = watch::channel(false);
        let client = LocalClient::new("http://127.0.0.1:9").unwrap();
        let auth = LocalAuth::Env(Secret::new("t".into()));
        let task = tokio::spawn(run_local(db.clone(), client, auth, Duration::from_secs(3600), stop));
        // Let it run its first query, then ask it to stop while it waits for the next one.
        while repo::poll_state(&db, SOURCE_LOCAL).await.unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        stop_tx.send_replace(true);
        tokio::time::timeout(Duration::from_secs(5), task).await.expect("the poller did not stop").unwrap();
    }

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

    #[tokio::test]
    async fn a_failure_to_record_the_poll_state_is_logged() {
        let db = crate::db::open_memory().await.unwrap();
        db.call(|c| c.execute_batch("DROP TABLE poll_state")).await.unwrap();
        let client = LocalClient::new("http://127.0.0.1:9").unwrap();
        let auth = LocalAuth::File("/path/that/does/not/exist/authtoken.secret".into());
        let logs = captured_logs(async {
            let err = poll_local_once(&db, &client, &auth).await.unwrap_err();
            assert_eq!(err, "token_unreadable:NotFound", "the query result is still returned");
        })
        .await;
        assert!(logs.contains("could not record the poll state") && logs.contains("source=\"local\""), "{logs}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_regular_file_is_read_as_the_local_token() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("zt-aw-token-kinds-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (fifo, fifo_link, file, file_link) = (dir.join("fifo"), dir.join("fifo-link"), dir.join("file"), dir.join("file-link"));
        let made_fifo = std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success());
        std::os::unix::fs::symlink(&fifo, &fifo_link).unwrap();
        std::fs::write(&file, "test-token\n").unwrap();
        std::os::unix::fs::symlink(&file, &file_link).unwrap();

        let mut results = Vec::new();
        // A FIFO with no writer would block a read for ever, so every case gets a time limit.
        for path in [&fifo, &fifo_link, &dir, std::path::Path::new("/dev/null"), &file, &file_link] {
            let auth = LocalAuth::File(path.to_path_buf());
            let read = match tokio::time::timeout(Duration::from_secs(5), local_token(&auth)).await {
                Ok(token) => token.map(|t| t.expose().to_string()),
                Err(_) => Err("blocked".to_string()),
            };
            results.push(read);
        }
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(made_fifo, "mkfifo failed");
        let not_a_file = Err("token_not_a_file".to_string());
        assert_eq!(results[..4], vec![not_a_file; 4], "FIFO, link to it, folder, device");
        let token = Ok("test-token".to_string());
        assert_eq!(results[4..], [token.clone(), token], "file and link to it");
    }

    #[test]
    fn retention_cutoff_uses_checked_arithmetic() {
        assert_eq!(retention_cutoff(1_000_000, Duration::from_secs(86_400)), Some(1_000_000 - 86_400));
        assert_eq!(retention_cutoff(1_000_000, Duration::ZERO), Some(1_000_000));
        assert_eq!(retention_cutoff(0, Duration::from_secs(3650 * 86_400)), Some(-3650 * 86_400));
        assert_eq!(retention_cutoff(i64::MIN + 10, Duration::from_secs(11)), None, "underflow");
        assert_eq!(retention_cutoff(1_000_000, Duration::from_secs(u64::MAX)), None, "does not fit in i64");
    }
}
