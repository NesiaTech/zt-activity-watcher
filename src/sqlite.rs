// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! An async handle to a single SQLite connection that lives in its own thread.
//!
//! SQLite calls block, so every call runs in a dedicated thread, one after another, and the async side
//! waits for its result. The handle is cheap to clone; the connection is closed when the last handle is
//! dropped, and [`Connection::closed`] lets a caller wait for that. A call that panics fails with
//! `Error::Panicked` and the thread keeps serving later calls.

use std::{
    fmt,
    future::Future,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::mpsc,
    thread,
};
use tokio::sync::{oneshot, watch};

pub use rusqlite;

type Job = Box<dyn FnOnce(&mut rusqlite::Connection) + Send + 'static>;

/// Error of a call: the connection is gone, the call panicked or the call itself failed.
#[derive(Debug)]
pub enum Error<E = rusqlite::Error> {
    /// The connection thread is no longer running.
    ConnectionClosed,
    /// The call panicked. An open transaction is rolled back as it unwinds; the connection stays usable.
    Panicked,
    /// The error returned by the call.
    Call(E),
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::ConnectionClosed => f.write_str("the database connection is closed"),
            Error::Panicked => f.write_str("a database call panicked"),
            Error::Call(e) => e.fmt(f),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::ConnectionClosed | Error::Panicked => None,
            Error::Call(e) => e.source(),
        }
    }
}

/// Cloneable handle to the connection.
#[derive(Clone)]
pub struct Connection {
    jobs: mpsc::Sender<Job>,
    /// Never sent to: the connection thread drops its sender once the connection is closed.
    closed: watch::Receiver<()>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Connection { .. }")
    }
}

impl Connection {
    /// Opens (or creates) the database file at `path`.
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_owned();
        Self::start(move || rusqlite::Connection::open(path)).await
    }

    /// Opens a new in-memory database.
    pub async fn open_in_memory() -> Result<Self, Error> {
        Self::start(rusqlite::Connection::open_in_memory).await
    }

    async fn start(open: impl FnOnce() -> rusqlite::Result<rusqlite::Connection> + Send + 'static) -> Result<Self, Error> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let (opened_tx, opened_rx) = oneshot::channel();
        let (closed_tx, closed) = watch::channel(());
        thread::spawn(move || {
            let mut conn = match open() {
                Ok(conn) => conn,
                Err(e) => {
                    let _ = opened_tx.send(Err(e));
                    return;
                }
            };
            if opened_tx.send(Ok(())).is_err() {
                return;
            }
            // Runs until every handle has been dropped; then the connection is closed. Closing the last
            // connection to a database in WAL mode checkpoints it and removes the `-wal` and `-shm` files.
            while let Ok(job) = queue.recv() {
                job(&mut conn);
            }
            drop(conn);
            drop(closed_tx);
        });
        match opened_rx.await {
            Ok(Ok(())) => Ok(Connection { jobs, closed }),
            Ok(Err(e)) => Err(Error::Call(e)),
            Err(_) => Err(Error::ConnectionClosed),
        }
    }

    /// Resolves once the connection has been closed, that is, after every handle has been dropped and the
    /// calls already queued have run. The future does not keep the connection open, so it can be awaited
    /// after dropping the handle it came from.
    pub fn closed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut closed = self.closed.clone();
        async move {
            // Nothing is ever sent: `changed` only returns, with an error, once the sender is gone.
            while closed.changed().await.is_ok() {}
        }
    }

    /// Runs `function` with the connection in the connection thread and returns its result.
    pub async fn call<F, R, E>(&self, function: F) -> Result<R, Error<E>>
    where
        F: FnOnce(&mut rusqlite::Connection) -> Result<R, E> + Send + 'static,
        R: Send + 'static,
        E: Send + 'static,
    {
        let (result_tx, result_rx) = oneshot::channel();
        self.jobs
            .send(Box::new(move |conn| {
                // A panic must not end the thread: every later call would fail. The connection is not left
                // half-used (rusqlite rolls back a transaction dropped while unwinding), so it is safe to go on.
                let result = catch_unwind(AssertUnwindSafe(|| function(conn))).map_err(|_| {
                    tracing::error!("a database call panicked; the connection keeps serving");
                    Error::Panicked
                });
                let _ = result_tx.send(result);
            }))
            .map_err(|_| Error::ConnectionClosed)?;
        result_rx.await.map_err(|_| Error::ConnectionClosed)??.map_err(Error::Call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn calls_run_in_order_on_the_same_connection() {
        let db = Connection::open_in_memory().await.unwrap();
        db.call(|c| c.execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (1);")).await.unwrap();
        let other = db.clone();
        other.call(|c| c.execute("INSERT INTO t VALUES (2)", [])).await.unwrap();
        let sum: i64 = db.call(|c| c.query_row("SELECT sum(n) FROM t", [], |r| r.get(0))).await.unwrap();
        assert_eq!(sum, 3);
    }

    #[tokio::test]
    async fn call_errors_are_returned_and_the_connection_keeps_working() {
        let db = Connection::open_in_memory().await.unwrap();
        let err = db.call(|c| c.execute("NOT SQL", [])).await.unwrap_err();
        assert!(matches!(err, Error::Call(_)), "{err:?}");
        assert!(db.call(|c| c.execute_batch("SELECT 1")).await.is_ok());
    }

    #[tokio::test]
    async fn a_panicking_call_fails_and_the_connection_keeps_working() {
        let db = Connection::open_in_memory().await.unwrap();
        db.call(|c| c.execute_batch("CREATE TABLE t (n INTEGER)")).await.unwrap();
        let err = db
            .call(|c| -> rusqlite::Result<()> {
                let tx = c.transaction()?;
                tx.execute("INSERT INTO t VALUES (1)", [])?;
                panic!("a bug inside a database call");
            })
            .await
            .unwrap_err();
        assert!(matches!(err, Error::<rusqlite::Error>::Panicked), "{err:?}");
        assert_eq!(err.to_string(), "a database call panicked");
        // The thread is still there, and the transaction of the panicking call was rolled back.
        let count: i64 = db.call(|c| c.query_row("SELECT count(*) FROM t", [], |r| r.get(0))).await.unwrap();
        assert_eq!(count, 0);
        db.call(|c| c.execute("INSERT INTO t VALUES (2)", [])).await.unwrap();
    }

    #[tokio::test]
    async fn closed_resolves_once_the_last_handle_is_dropped() {
        let db = Connection::open_in_memory().await.unwrap();
        let other = db.clone();
        let mut closed = std::pin::pin!(db.closed());
        drop(db);
        let still_open = tokio::time::timeout(std::time::Duration::from_millis(50), closed.as_mut()).await;
        assert!(still_open.is_err(), "a handle is still alive");
        other.call(|c| c.execute_batch("SELECT 1")).await.unwrap();
        drop(other);
        tokio::time::timeout(std::time::Duration::from_secs(10), closed).await.expect("the connection was closed");
    }

    #[tokio::test]
    async fn opening_an_impossible_path_fails() {
        // A regular file with a unique name can never be a directory, so nothing can exist below it.
        let file = std::env::temp_dir().join(format!("zt-aw-not-a-dir-{}-{:?}", std::process::id(), thread::current().id()));
        std::fs::write(&file, b"").unwrap();
        let result = Connection::open(file.join("nested").join("db.sqlite")).await;
        std::fs::remove_file(&file).unwrap();
        assert!(matches!(result, Err(Error::Call(_))), "{result:?}");
    }
}
