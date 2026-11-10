// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Entry point: reads the configuration, opens the database, starts the pollers and serves the web interface.
//!
//! The process stops on Ctrl-C (and SIGTERM on Unix, and Ctrl-Break and closing the console on Windows) with an
//! orderly shutdown that ends with the database closed, and exits with an error if a poller or the web server
//! ends on its own.

use anyhow::{Context, Result, anyhow};
use std::{ffi::OsString, io::IsTerminal, sync::Arc, time::Duration};
use tokio::sync::watch;
use zt_activity_watcher::{
    config::Config,
    db,
    poller::{self, Pollers},
    state::{AppState, Settings},
    web,
    zt::{central::CentralClient, local::LocalClient},
};

/// How long the web server and the pollers get to finish once the shutdown starts, then the database to close,
/// and then the blocking work still running to end when the runtime stops.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

fn main() -> Result<()> {
    let runtime = tokio::runtime::Runtime::new().context("starting the async runtime")?;
    let result = runtime.block_on(run());
    // Dropping the runtime would wait for ever for blocking work that never ends, such as a file read on a file
    // system that does not answer. By now the database is closed, so that work is cut off after a bounded wait.
    runtime.shutdown_timeout(SHUTDOWN_GRACE);
    result
}

async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_ansi(log_colors(std::io::stdout().is_terminal(), std::env::var_os("NO_COLOR")))
        .init();

    tracing::info!(version = env!("CARGO_PKG_VERSION"), license = env!("CARGO_PKG_LICENSE"), "starting zt-activity-watcher");
    let cfg = Config::from_env()?;
    let db = db::open(&cfg.db_path).await?;
    tracing::info!(path = %cfg.db_path.display(), "database ready");
    let db_closed = db.closed();

    let mut pollers = Pollers::default();
    let central = CentralClient::new(&cfg.central_url, cfg.central_token.clone())?;
    let stop = pollers.stop_signal();
    pollers.spawn(
        poller::SOURCE_CENTRAL,
        poller::run_central(db.clone(), central, cfg.network_id.clone(), cfg.central_interval, cfg.retention, stop),
    );

    if cfg.local.enabled {
        tracing::info!(token_source = %cfg.local.auth.source(), "local zerotier-one polling enabled");
        let local = LocalClient::new(&cfg.local.url)?;
        let stop = pollers.stop_signal();
        pollers.spawn(poller::SOURCE_LOCAL, poller::run_local(db.clone(), local, cfg.local.auth.clone(), cfg.local_interval, stop));
    } else {
        tracing::info!("local zerotier-one polling disabled (ZTAW_LOCAL_ENABLED=false)");
    }

    let state = AppState {
        db,
        settings: Arc::new(Settings {
            default_max: cfg.default_max,
            default_lang: cfg.lang,
            credit: cfg.credit.clone(),
            allowed_hosts: cfg.allowed_hosts.clone(),
            local_enabled: cfg.local.enabled,
            central_interval: cfg.central_interval,
            local_interval: cfg.local_interval,
        }),
    };
    let app = web::router(state);

    if !cfg.bind.ip().is_loopback() {
        tracing::warn!(addr = %cfg.bind, "listening outside loopback: the app has no authentication");
    }
    let listener = tokio::net::TcpListener::bind(cfg.bind).await.with_context(|| format!("listening on {}", cfg.bind))?;
    // Registered before saying that the app is serving, so a signal sent as soon as that line appears stops it in order.
    let shutdown = shutdown_signal();
    tracing::info!("serving on http://{}", cfg.bind);

    let (stop_server, mut server_stop) = watch::channel(false);
    let mut server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = server_stop.wait_for(|stop| *stop).await;
            })
            .await
    });

    // Run until a shutdown signal arrives or something that must keep running ends.
    let mut server_result = None;
    let failure = tokio::select! {
        signal = shutdown => {
            tracing::info!(signal, "shutting down");
            None
        }
        ended = pollers.ended() => {
            tracing::error!(poller = ended.name, cause = ended.cause, "a poller stopped and the data would no longer update: exiting");
            Some(anyhow!("{ended}"))
        }
        result = &mut server => {
            server_result = Some(result);
            Some(anyhow!("the web server stopped unexpectedly"))
        }
    };

    // Aborting the server task does not stop graph layouts already running in `spawn_blocking`, and the runtime
    // waits for them when it shuts down. Each layout is bounded by its work budget (about a second in a debug
    // build) and at most `graph::MAX_CONCURRENT_LAYOUTS` run at once, so shutdown waits at most about that long
    // beyond the grace period.
    stop_server.send_replace(true);
    let server_done = async {
        match server_result {
            Some(result) => result,
            None => match tokio::time::timeout(SHUTDOWN_GRACE, &mut server).await {
                Ok(result) => result,
                Err(_) => {
                    tracing::warn!("the web server did not finish its open requests in time");
                    server.abort();
                    Ok(Ok(()))
                }
            },
        }
    };
    let (server_result, pollers_in_time) = tokio::join!(server_done, pollers.shutdown(SHUTDOWN_GRACE));
    if !pollers_in_time {
        tracing::warn!("a poller did not stop in time and was aborted");
    }
    // The server and the pollers held the last handles to the database. Closing it checkpoints the WAL and
    // removes the `-wal` and `-shm` files; returning from `main` first would end the process before that.
    if tokio::time::timeout(SHUTDOWN_GRACE, db_closed).await.is_err() {
        tracing::warn!("the database was not closed in time; its -wal and -shm files are kept and used on the next start");
    }
    match server_result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e).context("web server"),
        Err(e) => return Err(anyhow!("the web server task failed: {e}")),
    }
    match failure {
        Some(e) => Err(e),
        None => {
            tracing::info!("stopped");
            Ok(())
        }
    }
}

/// Whether the log, written to stdout, uses ANSI colors: only on a terminal, so a file or the journal gets
/// plain text, and never when `NO_COLOR` is set to a non-empty value (<https://no-color.org>).
fn log_colors(stdout_is_terminal: bool, no_color: Option<OsString>) -> bool {
    stdout_is_terminal && no_color.is_none_or(|v| v.is_empty())
}

/// Listens for the signals that ask the process to stop and resolves with the name of the first one: Ctrl-C
/// (SIGINT on Unix) everywhere, SIGTERM on Unix (what systemd, launchd and `docker stop` send) and, on Windows,
/// Ctrl-Break, closing the console window, logging off and shutting down.
///
/// The handlers are registered when this is called, not when the future is first polled: called before the
/// app says it is serving, a signal that arrives right after that is kept for the future instead of getting the
/// default action, which ends the process at once. A handler that cannot be registered is logged and that
/// signal is not listened for; the others still are.
fn shutdown_signal() -> impl Future<Output = &'static str> {
    // Registers one handler now and gives a future that resolves when its signal arrives, or never.
    #[cfg(any(unix, windows))]
    macro_rules! listen {
        ($register:expr, $name:literal) => {{
            let registered = match $register {
                Ok(events) => Some(events),
                Err(e) => {
                    tracing::warn!(error = %e, signal = $name, "cannot listen for this signal");
                    None
                }
            };
            async move {
                if let Some(mut events) = registered {
                    if events.recv().await.is_some() {
                        return;
                    }
                }
                std::future::pending::<()>().await;
            }
        }};
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let interrupt = listen!(signal(SignalKind::interrupt()), "SIGINT");
        let terminate = listen!(signal(SignalKind::terminate()), "SIGTERM");
        async move {
            tokio::select! {
                _ = interrupt => "SIGINT",
                _ = terminate => "SIGTERM",
            }
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
        // Without a handler Windows ends the process at once on these events. For closing the console,
        // logging off and shutting down, tokio keeps the event handler waiting, so Windows waits for the
        // process to exit up to its own limit (a few seconds) and the orderly shutdown usually fits; if it
        // takes longer, the database keeps its WAL and recovers on the next start. Logging off and shutting
        // down reach console programs only in some cases (services get them, for example).
        let ctrl_c = listen!(ctrl_c(), "Ctrl-C");
        let ctrl_break = listen!(ctrl_break(), "Ctrl-Break");
        let close = listen!(ctrl_close(), "console closed");
        let logoff = listen!(ctrl_logoff(), "logoff");
        let shutdown = listen!(ctrl_shutdown(), "shutdown");
        async move {
            tokio::select! {
                _ = ctrl_c => "Ctrl-C",
                _ = ctrl_break => "Ctrl-Break",
                _ = close => "console closed",
                _ = logoff => "logoff",
                _ = shutdown => "shutdown",
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        async {
            if let Err(e) = tokio::signal::ctrl_c().await {
                tracing::warn!(error = %e, "cannot listen for Ctrl-C");
                std::future::pending::<()>().await;
            }
            "Ctrl-C"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::log_colors;

    #[test]
    fn the_log_has_colors_only_on_a_terminal_without_no_color() {
        assert!(log_colors(true, None));
        assert!(log_colors(true, Some("".into())), "an empty NO_COLOR does not count");
        assert!(!log_colors(true, Some("1".into())));
        assert!(!log_colors(false, None), "a file, a pipe or the journal");
        assert!(!log_colors(false, Some("1".into())));
    }
}
