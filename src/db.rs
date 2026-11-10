// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! SQLite: the database is the shared state of the app.
//!
//! Migrations are only appended to the end of `MIGRATIONS`; an already published migration is never edited.

pub use crate::sqlite::Connection as Db;
use crate::sqlite::rusqlite;
use anyhow::{Context, Result};
use std::path::Path;

pub const MIGRATIONS: &[&str] = &[
    // 1: nodes seen by Central, local zerotier-one data and poller state.
    "CREATE TABLE nodes (
        device_id TEXT PRIMARY KEY,
        name TEXT NOT NULL DEFAULT '',
        status TEXT,
        ipv4 TEXT NOT NULL DEFAULT '[]',
        ipv6 TEXT NOT NULL DEFAULT '[]',
        agent_version TEXT,
        os TEXT,
        arch TEXT,
        last_seen_time INTEGER,
        last_seen_ip TEXT,
        present INTEGER NOT NULL DEFAULT 1,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE local_seen (
        device_id TEXT PRIMARY KEY,
        last_seen INTEGER,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE poll_state (
        source TEXT PRIMARY KEY,
        last_attempt_at INTEGER NOT NULL,
        last_ok_at INTEGER,
        last_error TEXT
    );",
    // 2: observation history (one row per node and query).
    "CREATE TABLE observations (
        id INTEGER PRIMARY KEY,
        device_id TEXT NOT NULL,
        observed_at INTEGER NOT NULL,
        source TEXT NOT NULL,
        last_seen_time INTEGER,
        last_seen_ip TEXT,
        status TEXT
    );
    CREATE INDEX observations_device_time ON observations (device_id, observed_at);
    CREATE INDEX observations_time ON observations (observed_at);",
    // 3: manual groups and node assignment (a node belongs to at most one group).
    // group_members does not reference nodes: if a node disappears from Central it keeps its assignment.
    "CREATE TABLE groups (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        color TEXT NOT NULL,
        position INTEGER NOT NULL
    );
    CREATE TABLE group_members (
        device_id TEXT PRIMARY KEY,
        group_id INTEGER NOT NULL REFERENCES groups (id) ON DELETE CASCADE
    );
    CREATE INDEX group_members_group ON group_members (group_id);",
    // 4: links of the local node with its peers (last successful query) and its own address.
    "CREATE TABLE local_links (
        device_id TEXT PRIMARY KEY,
        direct INTEGER NOT NULL,
        latency_ms INTEGER,
        last_receive INTEGER,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE local_node (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        address TEXT NOT NULL,
        updated_at INTEGER NOT NULL
    );",
    // 5: builds made before the first release stored the group color keys in Spanish; translate them to the
    // English keys (unknown keys are left unchanged). It changes nothing in a new database.
    "UPDATE groups SET color = CASE color
        WHEN 'azul' THEN 'blue' WHEN 'violeta' THEN 'violet' WHEN 'rosa' THEN 'pink' WHEN 'naranja' THEN 'orange'
        WHEN 'turquesa' THEN 'teal' WHEN 'marron' THEN 'brown' WHEN 'gris' THEN 'gray' WHEN 'lima' THEN 'lime'
        ELSE color END;",
];

/// Error while bringing the schema up to date.
#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    /// The database was written by a newer version of the app, with migrations this build does not know.
    #[error(
        "the database has schema version {found}, but this build of zt-activity-watcher only knows up to {known}: \
         it was written by a newer version, so upgrade the app (the database has not been modified)"
    )]
    TooNew { found: i64, known: usize },
    /// `PRAGMA user_version` holds a value no version of the app writes.
    #[error("the database has an invalid schema version ({0})")]
    Invalid(i64),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

pub fn migrate(conn: &mut rusqlite::Connection) -> Result<(), MigrateError> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let current = usize::try_from(current).map_err(|_| MigrateError::Invalid(current))?;
    if current > MIGRATIONS.len() {
        return Err(MigrateError::TooNew { found: current as i64, known: MIGRATIONS.len() });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        tx.commit()?;
    }
    Ok(())
}

async fn init(db: &Db) -> Result<()> {
    db.call(|conn| {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
        migrate(conn)
    })
    .await
    .context("running database migrations")
}

/// Opens (creating it if needed) the database at `path`. On Unix the directories it creates are private
/// (0700) and the database with its `-wal` and `-shm` files is only readable by its owner (0600): it holds
/// the composition of the network, public IPs and the history. An existing directory keeps its mode.
pub async fn open(path: &Path) -> Result<Db> {
    prepare_private_files(path)?;
    let db = Db::open(path).await.with_context(|| format!("opening {}", path.display()))?;
    db.call(|c| {
        c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        Ok::<(), rusqlite::Error>(())
    })
    .await?;
    // Again for the `-wal` and `-shm` files SQLite has just created.
    restrict_files(path).with_context(|| format!("setting the permissions of {}", path.display()))?;
    init(&db).await?;
    Ok(db)
}

/// Before SQLite opens anything: creates the missing directories and an empty database file, both private,
/// and makes an existing database and its existing `-wal` and `-shm` files private, so SQLite never reads
/// them (or creates new ones from their mode) while they are open to others.
fn prepare_private_files(path: &Path) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        create_private_dir(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    create_private_file(path).with_context(|| format!("creating {}", path.display()))?;
    restrict_files(path).with_context(|| format!("setting the permissions of {}", path.display()))
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// Creates the database file empty with mode 0600 when it does not exist yet, before SQLite opens it, so it
/// is never readable by others. SQLite gives its `-wal` and `-shm` files the mode of the database.
#[cfg(unix)]
fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(path).map(drop)
}

#[cfg(not(unix))]
fn create_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// The database and its WAL files, readable and writable only by their owner.
#[cfg(unix)]
fn restrict_files(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !suffix.is_empty() => {}
            other => other?,
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_files(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

pub async fn open_memory() -> Result<Db> {
    let db = Db::open_in_memory().await?;
    init(&db).await?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_5_translates_existing_color_keys() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        // State of a database created before migration 5.
        for sql in &MIGRATIONS[..4] {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 4").unwrap();
        for (i, c) in ["azul", "marron", "lima", "odd-color"].iter().enumerate() {
            conn.execute("INSERT INTO groups (name, color, position) VALUES (?1, ?2, ?3)", rusqlite::params![format!("g{i}"), c, i as i64])
                .unwrap();
        }
        migrate(&mut conn).unwrap();
        let colors: Vec<String> = conn
            .prepare("SELECT color FROM groups ORDER BY position")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(colors, ["blue", "brown", "lime", "odd-color"]);
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[tokio::test]
    async fn migrates_and_is_idempotent() {
        let db = open_memory().await.unwrap();
        let v: i64 = db
            .call(|c| {
                migrate(c)?;
                Ok::<_, MigrateError>(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?)
            })
            .await
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    /// FNV-1a, 64 bits: enough to notice any change in a migration without a new dependency.
    fn fnv1a64(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
    }

    #[test]
    fn published_migrations_never_change() {
        // Migrations 1 to 5 are published: their SQL must stay byte for byte as it is. A change of the schema
        // goes in a new migration appended to the end of MIGRATIONS, never in an existing one.
        const PUBLISHED: [u64; 5] =
            [0x9202_8cbf_2a1a_72a7, 0xe1d0_abb6_080a_8e26, 0x36db_b834_daba_ff44, 0xb400_1a48_e4bb_3997, 0x72a4_5ab1_bd83_c29b];
        assert!(MIGRATIONS.len() >= PUBLISHED.len(), "a published migration was removed");
        for (i, expected) in PUBLISHED.iter().enumerate() {
            assert_eq!(fnv1a64(MIGRATIONS[i].as_bytes()), *expected, "migration {} was edited", i + 1);
        }
    }

    #[test]
    fn fnv1a64_matches_the_reference_values() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn a_database_from_a_newer_version_is_refused_untouched() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        let newer = MIGRATIONS.len() as i64 + 1;
        conn.execute_batch(&format!("PRAGMA user_version = {newer}")).unwrap();
        let err = migrate(&mut conn).unwrap_err();
        assert!(matches!(err, MigrateError::TooNew { found, known } if found == newer && known == MIGRATIONS.len()), "{err:?}");
        assert!(err.to_string().contains("newer version"), "{err}");
        let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0)).unwrap();
        assert_eq!(tables, 0, "nothing is created");
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, newer);

        conn.execute_batch("PRAGMA user_version = -1").unwrap();
        assert!(matches!(migrate(&mut conn), Err(MigrateError::Invalid(-1))));
    }

    #[tokio::test]
    async fn opening_a_newer_database_fails_with_a_clear_message() {
        let dir = std::env::temp_dir().join(format!("zt-aw-newer-db-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("db.sqlite");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(&format!("PRAGMA user_version = {}", MIGRATIONS.len() + 3)).unwrap();
        }
        let err = format!("{:#}", open(&path).await.unwrap_err());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.contains("newer version"), "{err}");
    }

    #[tokio::test]
    async fn closing_the_database_removes_the_wal_files() {
        // A name that no other run uses, so a directory left by an earlier run that stopped halfway (perhaps with
        // the same PID) is never reused, and a guard that removes it even if the test fails before the end.
        struct RemoveOnDrop(std::path::PathBuf);
        impl Drop for RemoveOnDrop {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("zt-aw-close-{}-{nanos}", std::process::id()));
        let _cleanup = RemoveOnDrop(dir.clone());
        let path = dir.join(crate::config::DB_FILE);
        let db = open(&path).await.unwrap();
        db.call(|c| c.execute("INSERT INTO poll_state (source, last_attempt_at) VALUES ('central', 0)", [])).await.unwrap();
        let wal = [dir.join(format!("{}-wal", crate::config::DB_FILE)), dir.join(format!("{}-shm", crate::config::DB_FILE))];
        let while_open: Vec<bool> = wal.iter().map(|f| f.exists()).collect();
        let closed = db.closed();
        drop(db);
        let in_time = tokio::time::timeout(std::time::Duration::from_secs(10), closed).await.is_ok();
        // Once the connection is closed nothing holds the files, so the directory can go (Windows refuses to
        // remove a file that is still open).
        let after_close: Vec<bool> = wal.iter().map(|f| f.exists()).collect();
        let kept = rusqlite::Connection::open(&path)
            .and_then(|c| c.query_row("SELECT count(*) FROM poll_state", [], |r| r.get::<_, i64>(0)))
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(in_time, "the connection was not closed in time");
        assert_eq!(while_open, [true, true]);
        assert_eq!(after_close, [false, false], "the WAL was checkpointed and its files removed");
        assert_eq!(kept, 1, "the data is in the database file");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_data_directory_and_the_database_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let base = std::env::temp_dir().join(format!("zt-aw-perms-{}", std::process::id()));
        let path = base.join("nested").join(crate::config::DB_FILE);
        let db = open(&path).await.unwrap();
        // Write something so the WAL and shared memory files exist.
        db.call(|c| c.execute("INSERT INTO groups (name, color, position) VALUES ('g', 'blue', 0)", [])).await.unwrap();
        let dir = path.parent().unwrap();
        let checks = [(base.clone(), 0o700), (dir.to_path_buf(), 0o700), (path.clone(), 0o600)];
        let wal = [dir.join(format!("{}-wal", crate::config::DB_FILE)), dir.join(format!("{}-shm", crate::config::DB_FILE))];
        let result: Vec<_> = checks.iter().map(|(p, _)| mode(p)).chain(wal.iter().map(|p| mode(p))).collect();
        drop(db);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(result, [0o700, 0o700, 0o600, 0o600, 0o600]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_existing_database_is_made_private_but_an_existing_directory_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = std::env::temp_dir().join(format!("zt-aw-perms-existing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = dir.join("db.sqlite");
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let db = open(&path).await.unwrap();
        let (dir_mode, file_mode) = (mode(&dir), mode(&path));
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((dir_mode, file_mode), (0o755, 0o600));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_existing_database_and_its_wal_files_are_made_private_before_they_are_opened() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = std::env::temp_dir().join(format!("zt-aw-perms-before-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("db.sqlite");
        {
            // A database left by an earlier version, in WAL mode, with data in it.
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE kept (n INTEGER); INSERT INTO kept VALUES (7);").unwrap();
        }
        let files = [path.clone(), dir.join("db.sqlite-wal"), dir.join("db.sqlite-shm")];
        for f in &files {
            // Closing the connection removes the WAL files; they stay behind after a crash.
            std::fs::OpenOptions::new().append(true).create(true).open(f).unwrap();
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        // The step that runs before SQLite opens the database.
        prepare_private_files(&path).unwrap();
        let before_open: Vec<_> = files.iter().map(|f| mode(f)).collect();
        let db = open(&path).await.unwrap();
        let kept: i64 = db.call(|c| c.query_row("SELECT n FROM kept", [], |r| r.get(0))).await.unwrap();
        let after_open: Vec<_> = files.iter().map(|f| mode(f)).collect();
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(before_open, [0o600; 3]);
        assert_eq!(after_open, [0o600; 3]);
        assert_eq!(kept, 7, "the existing data is still there");
    }
}
