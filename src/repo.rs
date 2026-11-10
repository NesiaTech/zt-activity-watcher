// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Data access for nodes and poller state.

use crate::sqlite::rusqlite::{self, params};
use crate::{
    db::Db,
    domain::{NodeRow, is_device_id},
    zt::central::Member,
};
use anyhow::Result;
use std::time::Duration;

pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Longest node name stored, in characters. Longer ones are cut.
pub const MAX_NAME_CHARS: usize = 256;

/// Longest short text field stored (status, OS, architecture, agent version, IP addresses), in characters.
/// Some of them come from the node itself, so they are not trusted to be short.
pub const MAX_TEXT_CHARS: usize = 64;

/// Most managed IP addresses of each family stored for a node.
pub const MAX_IPS: usize = 64;

/// The first `max` characters of `s`.
fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Writes the result of a query to Central: updates the received nodes and marks the rest as absent.
pub async fn upsert_members(db: &Db, members: Vec<Member>, now: i64) -> Result<()> {
    db.call(move |conn| {
        let tx = conn.transaction()?;
        tx.execute("UPDATE nodes SET present = 0", [])?;
        {
            let mut st = tx.prepare(
                "INSERT INTO nodes (device_id, name, status, ipv4, ipv6, agent_version, os, arch,
                                    last_seen_time, last_seen_ip, present, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11)
                 ON CONFLICT(device_id) DO UPDATE SET
                    name = excluded.name, status = excluded.status, ipv4 = excluded.ipv4,
                    ipv6 = excluded.ipv6, agent_version = excluded.agent_version, os = excluded.os,
                    arch = excluded.arch, last_seen_time = excluded.last_seen_time,
                    last_seen_ip = excluded.last_seen_ip, present = 1, updated_at = excluded.updated_at",
            )?;
            for m in members {
                let id = m.device_id.trim().to_ascii_lowercase();
                if !is_device_id(&id) {
                    tracing::warn!("ignoring a member with an invalid deviceId");
                    continue;
                }
                let short = |v: &Option<String>| v.as_deref().map(|v| clip(v, MAX_TEXT_CHARS));
                let ips = |v: &[String]| {
                    let v: Vec<String> = v.iter().take(MAX_IPS).map(|ip| clip(ip, MAX_TEXT_CHARS)).collect();
                    serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
                };
                st.execute(params![
                    id,
                    clip(m.name.trim(), MAX_NAME_CHARS),
                    short(&m.status),
                    ips(&m.ipv4_assignments),
                    ips(&m.ipv6_assignments),
                    short(&m.agent_version),
                    short(&m.os),
                    short(&m.arch),
                    m.last_seen_time,
                    short(&m.last_seen_ip),
                    now
                ])?;
            }
        }
        tx.commit()?;
        Ok::<(), rusqlite::Error>(())
    })
    .await?;
    Ok(())
}

/// Replaces the local zerotier-one data with that of the last successful query.
pub async fn replace_local_seen(db: &Db, seen: Vec<(String, Option<i64>)>, now: i64) -> Result<()> {
    in_transaction(db, move |tx| write_local_seen(tx, seen, now)).await
}

async fn in_transaction(db: &Db, f: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<()> + Send + 'static) -> Result<()> {
    db.call(move |conn| {
        let tx = conn.transaction()?;
        f(&tx)?;
        tx.commit()
    })
    .await?;
    Ok(())
}

fn write_local_seen(tx: &rusqlite::Transaction<'_>, seen: Vec<(String, Option<i64>)>, now: i64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM local_seen", [])?;
    let mut st = tx.prepare("INSERT OR REPLACE INTO local_seen (device_id, last_seen, updated_at) VALUES (?1, ?2, ?3)")?;
    for (id, ts) in seen {
        st.execute(params![id.to_ascii_lowercase(), ts, now])?;
    }
    Ok(())
}

pub async fn record_poll(db: &Db, source: &'static str, now: i64, result: Result<(), String>) -> Result<()> {
    db.call(move |conn| {
        match result {
            Ok(()) => conn.execute(
                "INSERT INTO poll_state (source, last_attempt_at, last_ok_at, last_error) VALUES (?1, ?2, ?2, NULL)
                 ON CONFLICT(source) DO UPDATE SET last_attempt_at = ?2, last_ok_at = ?2, last_error = NULL",
                params![source, now],
            )?,
            Err(e) => conn.execute(
                "INSERT INTO poll_state (source, last_attempt_at, last_ok_at, last_error) VALUES (?1, ?2, NULL, ?3)
                 ON CONFLICT(source) DO UPDATE SET last_attempt_at = ?2, last_error = ?3",
                params![source, now, e],
            )?,
        };
        Ok::<(), rusqlite::Error>(())
    })
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PollState {
    pub last_attempt_at: i64,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
}

impl PollState {
    /// The last query was successful. It does not look at how long ago that was: use [`PollState::healthy_at`]
    /// to also require that the poller is still running.
    pub fn healthy(&self) -> bool {
        self.last_error.is_none() && self.last_ok_at.is_some()
    }

    /// The last query was successful and the poller, which runs every `interval`, is still trying: its last
    /// attempt is at most [`stale_after`] seconds old at `now`. A poller that stopped querying is not healthy,
    /// whatever its last result was.
    pub fn healthy_at(&self, now: i64, interval: Duration) -> bool {
        self.healthy() && now.saturating_sub(self.last_attempt_at) <= stale_after(interval)
    }
}

/// Age in seconds of the last attempt after which a poller that runs every `interval` counts as stopped:
/// three intervals, and at least one interval plus a minute (room for slow queries and timeouts).
pub fn stale_after(interval: Duration) -> i64 {
    let secs = i64::try_from(interval.as_secs()).unwrap_or(i64::MAX);
    secs.saturating_mul(3).max(secs.saturating_add(60))
}

pub async fn poll_state(db: &Db, source: &'static str) -> Result<Option<PollState>> {
    Ok(db
        .call(move |conn| {
            let mut st = conn.prepare("SELECT last_attempt_at, last_ok_at, last_error FROM poll_state WHERE source = ?1")?;
            let mut rows =
                st.query_map([source], |r| Ok(PollState { last_attempt_at: r.get(0)?, last_ok_at: r.get(1)?, last_error: r.get(2)? }))?;
            rows.next().transpose()
        })
        .await?)
}

fn json_list(s: String) -> Vec<String> {
    serde_json::from_str(&s).unwrap_or_default()
}

const NODE_SELECT: &str = "SELECT n.device_id, n.name, n.status, n.ipv4, n.ipv6, n.agent_version, n.os, n.arch,
        n.last_seen_time, n.last_seen_ip, l.last_seen, n.present
 FROM nodes n LEFT JOIN local_seen l ON l.device_id = n.device_id";

fn map_node(r: &rusqlite::Row<'_>) -> rusqlite::Result<(NodeRow, bool)> {
    Ok((
        NodeRow {
            device_id: r.get(0)?,
            name: r.get(1)?,
            status: r.get(2)?,
            ipv4: json_list(r.get(3)?),
            ipv6: json_list(r.get(4)?),
            agent_version: r.get(5)?,
            os: r.get(6)?,
            arch: r.get(7)?,
            last_seen_time: r.get(8)?,
            last_seen_ip: r.get(9)?,
            local_seen: r.get(10)?,
        },
        r.get::<_, i64>(11)? == 1,
    ))
}

/// Nodes present in Central, ordered by name (or ID when unnamed).
pub async fn list_nodes(db: &Db) -> Result<Vec<NodeRow>> {
    Ok(db
        .call(|conn| {
            let mut st = conn.prepare(&format!("{NODE_SELECT} WHERE n.present = 1"))?;
            let mut v = st.query_map([], map_node)?.map(|r| r.map(|(n, _)| n)).collect::<rusqlite::Result<Vec<_>>>()?;
            v.sort_by_cached_key(|n| (n.display_name().to_lowercase(), n.device_id.clone()));
            Ok::<_, rusqlite::Error>(v)
        })
        .await?)
}

/// A known node, whether or not it is present in the last query to Central. The boolean says whether it is present.
pub async fn get_node(db: &Db, id: &str) -> Result<Option<(NodeRow, bool)>> {
    let id = id.to_ascii_lowercase();
    Ok(db
        .call(move |conn| {
            let mut st = conn.prepare(&format!("{NODE_SELECT} WHERE n.device_id = ?1"))?;
            let mut rows = st.query_map([id], map_node)?;
            rows.next().transpose()
        })
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;

    fn members() -> Vec<Member> {
        serde_json::from_str(include_str!("../tests/fixtures/central_members.json")).unwrap()
    }

    #[tokio::test]
    async fn upsert_and_listing() {
        let db = open_memory().await.unwrap();
        upsert_members(&db, members(), 1000).await.unwrap();
        let nodes = list_nodes(&db).await.unwrap();
        assert_eq!(nodes.len(), 4);
        // Ordered by name or ID: the unnamed one (c3d4e5f6a7), camera, laptop, server.
        let names: Vec<_> = nodes.iter().map(|n| n.display_name().to_string()).collect();
        assert_eq!(names, ["c3d4e5f6a7", "camera-four", "laptop-two", "server-one"]);
        assert_eq!(nodes[3].ipv4, ["192.0.2.10"]);
        assert_eq!(nodes[0].last_seen_time, None);
    }

    #[tokio::test]
    async fn long_text_fields_are_cut_when_stored() {
        let db = open_memory().await.unwrap();
        let long = "é".repeat(5000);
        let ips: Vec<String> = (0..500).map(|i| format!("198.51.100.{}", i % 256)).collect();
        let member = serde_json::json!({
            "deviceId": "a1b2c3d4e5", "name": long, "status": long, "os": long, "arch": long,
            "agentVersion": long, "lastSeenIp": long, "ipv4Assignments": ips, "ipv6Assignments": [long],
        });
        upsert_members(&db, vec![serde_json::from_value(member).unwrap()], 1000).await.unwrap();
        let (n, _) = get_node(&db, "a1b2c3d4e5").await.unwrap().unwrap();
        assert_eq!(n.name.chars().count(), MAX_NAME_CHARS);
        for field in [&n.status, &n.os, &n.arch, &n.agent_version, &n.last_seen_ip] {
            assert_eq!(field.as_deref().unwrap().chars().count(), MAX_TEXT_CHARS);
        }
        assert_eq!(n.ipv4.len(), MAX_IPS);
        assert_eq!(n.ipv6[0].chars().count(), MAX_TEXT_CHARS);
    }

    #[tokio::test]
    async fn node_that_disappears_stops_being_listed_and_comes_back() {
        let db = open_memory().await.unwrap();
        upsert_members(&db, members(), 1000).await.unwrap();
        let mut fewer = members();
        fewer.pop();
        upsert_members(&db, fewer, 2000).await.unwrap();
        assert_eq!(list_nodes(&db).await.unwrap().len(), 3);
        upsert_members(&db, members(), 3000).await.unwrap();
        assert_eq!(list_nodes(&db).await.unwrap().len(), 4);
    }

    #[tokio::test]
    async fn get_node_includes_absent_nodes() {
        let db = open_memory().await.unwrap();
        upsert_members(&db, members(), 1000).await.unwrap();
        let mut fewer = members();
        fewer.remove(0);
        upsert_members(&db, fewer, 2000).await.unwrap();
        let (n, present) = get_node(&db, "A1B2C3D4E5").await.unwrap().unwrap();
        assert_eq!(n.name, "server-one");
        assert!(!present);
        assert!(get_node(&db, "0000000000").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn poll_state_tracks_the_last_success() {
        let db = open_memory().await.unwrap();
        assert_eq!(poll_state(&db, "central").await.unwrap(), None);
        record_poll(&db, "central", 10, Ok(())).await.unwrap();
        assert!(poll_state(&db, "central").await.unwrap().unwrap().healthy());
        record_poll(&db, "central", 20, Err("failure".into())).await.unwrap();
        let s = poll_state(&db, "central").await.unwrap().unwrap();
        assert!(!s.healthy());
        assert_eq!(s.last_ok_at, Some(10));
    }

    #[test]
    fn a_poller_that_stopped_trying_is_not_healthy() {
        let every = Duration::from_secs(60);
        assert_eq!(stale_after(every), 180);
        assert_eq!(stale_after(Duration::from_secs(10)), 70, "at least one interval plus a minute");
        assert_eq!(stale_after(Duration::from_secs(u64::MAX)), i64::MAX);
        let ok = PollState { last_attempt_at: 1000, last_ok_at: Some(1000), last_error: None };
        assert!(ok.healthy_at(1000, every));
        assert!(ok.healthy_at(1180, every));
        assert!(!ok.healthy_at(1181, every), "the last attempt is too old");
        assert!(ok.healthy(), "healthy() alone ignores the age");
        let failed = PollState { last_error: Some("connect".into()), ..ok.clone() };
        assert!(!failed.healthy_at(1000, every));
        let never_ok = PollState { last_ok_at: None, ..ok };
        assert!(!never_ok.healthy_at(1000, every));
    }
}
