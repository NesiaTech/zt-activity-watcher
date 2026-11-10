// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Runs the real binary and stops it with SIGTERM, as systemd, launchd and `docker stop` do. Unix only: there
//! is no simple way to send Ctrl-C to a child process on Windows.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const DB_FILE: &str = "zt-activity-watcher.sqlite";

#[test]
fn an_orderly_shutdown_closes_the_database_and_removes_the_wal_files() {
    let dir = std::env::temp_dir().join(format!("zt-aw-shutdown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Only invented values, and no ZTAW_ORG_ID, which is optional. Central points to a closed loopback port, so
    // every query fails at once.
    let mut child = Command::new(env!("CARGO_BIN_EXE_zt-activity-watcher"))
        .env_clear()
        .env("ZTAW_CENTRAL_TOKEN", "fake-central-token")
        .env("ZTAW_NETWORK_ID", "0123456789abcdef")
        .env("ZTAW_CENTRAL_URL", "http://127.0.0.1:9")
        .env("ZTAW_LOCAL_ENABLED", "false")
        .env("ZTAW_BIND", "127.0.0.1:0")
        .env("ZTAW_DATA_DIR", &dir)
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("the binary starts");

    let (lines_tx, lines) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = lines_tx.send(line);
        }
    });
    let mut log = Vec::new();
    let mut wait_for = |text: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while let Ok(line) = lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            let found = line.contains(text);
            log.push(line);
            if found {
                return true;
            }
        }
        false
    };

    // The app registers its signal handlers before it logs this line, so SIGTERM can be sent right away.
    let serving = wait_for("serving on");
    let wal_while_running = dir.join(format!("{DB_FILE}-wal")).exists();
    let signalled = Command::new("kill").args(["-TERM", &child.id().to_string()]).status().is_ok_and(|s| s.success());
    let stopped = signalled && wait_for("stopped");
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let left: Vec<String> = ["-wal", "-shm"].iter().map(|s| format!("{DB_FILE}{s}")).filter(|f| Path::new(&dir).join(f).exists()).collect();
    let db_exists = dir.join(DB_FILE).exists();
    std::fs::remove_dir_all(&dir).unwrap();

    let log = log.join("\n");
    assert!(serving, "the app did not start:\n{log}");
    assert!(wal_while_running, "the database is in WAL mode while the app runs");
    assert!(signalled, "SIGTERM could not be sent");
    assert!(stopped, "no \"stopped\" in the log:\n{log}");
    assert!(status.is_some_and(|s| s.success()), "exit status {status:?}:\n{log}");
    assert!(db_exists);
    assert!(left.is_empty(), "left behind after the shutdown: {left:?}\n{log}");
    assert!(!log.contains('\x1b'), "the log is not a terminal, so it has no ANSI colors:\n{log}");
}
