// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Data access for nodes and poller state.

use crate::sqlite::rusqlite::{self, OptionalExtension, params};
use crate::{
    db::Db,
    domain::{MAX_CLOCK_SKEW_SECS, NodeRow, is_device_id},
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
            let mut obs = tx.prepare(
                "INSERT INTO observations (device_id, observed_at, source, last_seen_time, last_seen_ip, status)
                 VALUES (?1, ?2, 'central', ?3, ?4, ?5)",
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
                let (status, last_seen_ip) = (short(&m.status), short(&m.last_seen_ip));
                st.execute(params![
                    id,
                    clip(m.name.trim(), MAX_NAME_CHARS),
                    status,
                    ips(&m.ipv4_assignments),
                    ips(&m.ipv6_assignments),
                    short(&m.agent_version),
                    short(&m.os),
                    short(&m.arch),
                    m.last_seen_time,
                    last_seen_ip,
                    now
                ])?;
                obs.execute(params![id, now, m.last_seen_time, last_seen_ip, status])?;
            }
        }
        tx.commit()?;
        Ok::<(), rusqlite::Error>(())
    })
    .await?;
    Ok(())
}

/// Replaces the local zerotier-one data with that of the last successful query.
/// The local history only gets a row when a node's value changes compared to the previous query
/// (so it does not grow with every query) and only for nodes known to Central. A node the local service saw
/// before Central listed it gets its first local row as soon as Central knows it, even if its value is the same.
pub async fn replace_local_seen(db: &Db, seen: Vec<(String, Option<i64>)>, now: i64) -> Result<()> {
    in_transaction(db, move |tx| write_local_seen(tx, seen, now)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalLink {
    pub device_id: String,
    pub direct: bool,
    pub latency_ms: Option<i64>,
    pub last_receive: Option<i64>,
}

/// Replaces the local node's links with those of the last successful query.
pub async fn replace_local_links(db: &Db, node: Option<String>, links: Vec<LocalLink>, now: i64) -> Result<()> {
    in_transaction(db, move |tx| write_local_links(tx, node, links, now)).await
}

/// Everything a successful local query produces (values, history, local node and links), written in a single
/// transaction: either all of it is stored or none of it.
pub async fn store_local_poll(
    db: &Db,
    node: Option<String>,
    seen: Vec<(String, Option<i64>)>,
    links: Vec<LocalLink>,
    now: i64,
) -> Result<()> {
    in_transaction(db, move |tx| {
        write_local_seen(tx, seen, now)?;
        write_local_links(tx, node, links, now)
    })
    .await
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
    let previous: std::collections::HashMap<String, Option<i64>> = {
        let mut st = tx.prepare("SELECT device_id, last_seen FROM local_seen")?;
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    tx.execute("DELETE FROM local_seen", [])?;
    let mut st = tx.prepare("INSERT OR REPLACE INTO local_seen (device_id, last_seen, updated_at) VALUES (?1, ?2, ?3)")?;
    let mut obs = tx.prepare(
        "INSERT INTO observations (device_id, observed_at, source, last_seen_time)
         SELECT ?1, ?2, 'local', ?3 WHERE EXISTS (SELECT 1 FROM nodes WHERE device_id = ?1)
            AND (?4 OR NOT EXISTS (SELECT 1 FROM observations WHERE device_id = ?1 AND source = 'local'))",
    )?;
    for (id, ts) in seen {
        let id = id.to_ascii_lowercase();
        st.execute(params![id, ts, now])?;
        let changed = previous.get(&id) != Some(&ts);
        obs.execute(params![id, now, ts, changed])?;
    }
    Ok(())
}

fn write_local_links(tx: &rusqlite::Transaction<'_>, node: Option<String>, links: Vec<LocalLink>, now: i64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM local_links", [])?;
    tx.execute("DELETE FROM local_node", [])?;
    if let Some(addr) = node {
        tx.execute("INSERT INTO local_node (id, address, updated_at) VALUES (1, ?1, ?2)", params![addr.to_ascii_lowercase(), now])?;
    }
    let mut st = tx.prepare(
        "INSERT OR REPLACE INTO local_links (device_id, direct, latency_ms, last_receive, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for l in links {
        st.execute(params![l.device_id.to_ascii_lowercase(), l.direct as i64, l.latency_ms, l.last_receive, now])?;
    }
    Ok(())
}

/// Address of the local node, as reported by the last successful local query.
pub async fn local_node(db: &Db) -> Result<Option<String>> {
    Ok(db.call(|conn| conn.query_row("SELECT address FROM local_node WHERE id = 1", [], |r| r.get(0)).optional()).await?)
}

/// Address of the local node and its links, ordered by node ID.
pub async fn local_links(db: &Db) -> Result<(Option<String>, Vec<LocalLink>)> {
    Ok(db
        .call(|conn| {
            let node: Option<String> = conn.query_row("SELECT address FROM local_node WHERE id = 1", [], |r| r.get(0)).optional()?;
            let mut st = conn.prepare("SELECT device_id, direct, latency_ms, last_receive FROM local_links ORDER BY device_id")?;
            let links = st
                .query_map([], |r| {
                    Ok(LocalLink { device_id: r.get(0)?, direct: r.get::<_, i64>(1)? == 1, latency_ms: r.get(2)?, last_receive: r.get(3)? })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok::<_, rusqlite::Error>((node, links))
        })
        .await?)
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
        n.last_seen_time, n.last_seen_ip, l.last_seen, n.present, gm.group_id
 FROM nodes n LEFT JOIN local_seen l ON l.device_id = n.device_id
 LEFT JOIN group_members gm ON gm.device_id = n.device_id";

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
            group_id: r.get(12)?,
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

#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub observed_at: i64,
    pub source: String,
    pub last_seen_time: Option<i64>,
    pub last_seen_ip: Option<String>,
    pub status: Option<String>,
}

pub async fn recent_observations(db: &Db, id: &str, limit: i64) -> Result<Vec<Observation>> {
    let id = id.to_ascii_lowercase();
    Ok(db
        .call(move |conn| {
            let mut st = conn.prepare(
                "SELECT observed_at, source, last_seen_time, last_seen_ip, status FROM observations
                 WHERE device_id = ?1 ORDER BY observed_at DESC, id DESC LIMIT ?2",
            )?;
            st.query_map(params![id, limit], |r| {
                Ok(Observation {
                    observed_at: r.get(0)?,
                    source: r.get(1)?,
                    last_seen_time: r.get(2)?,
                    last_seen_ip: r.get(3)?,
                    status: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })
        .await?)
}

/// Queries to Central within the window in which the node was within the threshold, over the total number of queries.
/// A "last seen" time more than [`MAX_CLOCK_SKEW_SECS`] after its query comes from a wrong clock and does not count
/// as within.
pub async fn availability(db: &Db, id: &str, now: i64, window_secs: i64, max_secs: i64) -> Result<(i64, i64)> {
    let id = id.to_ascii_lowercase();
    Ok(db
        .call(move |conn| {
            conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN last_seen_time IS NOT NULL
                                           AND last_seen_time - observed_at <= ?5
                                           AND observed_at - last_seen_time <= ?4 THEN 1 ELSE 0 END), 0),
                        COUNT(*)
                 FROM observations
                 WHERE device_id = ?1 AND source = 'central' AND observed_at >= ?2 AND observed_at <= ?3",
                params![id, now.saturating_sub(window_secs), now, max_secs, MAX_CLOCK_SKEW_SECS],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .await?)
}

/// Deletes observations older than `cutoff`. Returns how many.
pub async fn prune_observations(db: &Db, cutoff: i64) -> Result<usize> {
    Ok(db.call(move |conn| conn.execute("DELETE FROM observations WHERE observed_at < ?1", [cutoff])).await?)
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
        let obs = recent_observations(&db, "a1b2c3d4e5", 1).await.unwrap();
        assert_eq!(obs[0].last_seen_ip.as_deref().unwrap().chars().count(), MAX_TEXT_CHARS);
        assert_eq!(obs[0].status.as_deref().unwrap().chars().count(), MAX_TEXT_CHARS);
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
    async fn history_percentage_and_pruning() {
        let db = open_memory().await.unwrap();
        let mk = |seen: Option<i64>| -> Vec<Member> {
            let t = seen.map(|s| format!("\"lastSeenTime\": {s},")).unwrap_or_default();
            serde_json::from_str(&format!(r#"[{{ {t} "deviceId": "a1b2c3d4e5", "name": "x", "status": "authorized" }}]"#)).unwrap()
        };
        // Four queries every 10 minutes; the node was within the 15 min threshold in two of them.
        let base = 1_000_000;
        upsert_members(&db, mk(Some(base - 60)), base).await.unwrap();
        upsert_members(&db, mk(Some(base - 60)), base + 600).await.unwrap();
        upsert_members(&db, mk(None), base + 1200).await.unwrap();
        upsert_members(&db, mk(Some(base - 60)), base + 1800).await.unwrap();
        let now = base + 1800;
        // Threshold 15 min: queries 1 (60 s) and 2 (660 s) within; 3 no data; 4 (1860 s) outside.
        assert_eq!(availability(&db, "a1b2c3d4e5", now, 86_400, 900).await.unwrap(), (2, 4));
        // Short window: only the last two queries.
        assert_eq!(availability(&db, "a1b2c3d4e5", now, 700, 900).await.unwrap(), (0, 2));
        assert_eq!(availability(&db, "ffffffffff", now, 86_400, 900).await.unwrap(), (0, 0));

        let obs = recent_observations(&db, "a1b2c3d4e5", 3).await.unwrap();
        assert_eq!(obs.len(), 3);
        assert_eq!(obs[0].observed_at, base + 1800);

        assert_eq!(prune_observations(&db, base + 1000).await.unwrap(), 2);
        assert_eq!(recent_observations(&db, "a1b2c3d4e5", 10).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn last_seen_times_in_the_future_do_not_count_as_within() {
        let db = open_memory().await.unwrap();
        let mk = |seen: i64| -> Vec<Member> {
            serde_json::from_str(&format!(r#"[{{ "lastSeenTime": {seen}, "deviceId": "a1b2c3d4e5", "name": "x" }}]"#)).unwrap()
        };
        let base = 1_000_000;
        // Within the clock skew tolerance: counts. A year ahead, or just beyond the tolerance: it does not.
        upsert_members(&db, mk(base + MAX_CLOCK_SKEW_SECS), base).await.unwrap();
        upsert_members(&db, mk(base + 600 + 365 * 86_400), base + 600).await.unwrap();
        upsert_members(&db, mk(base + 1200 + MAX_CLOCK_SKEW_SECS + 1), base + 1200).await.unwrap();
        assert_eq!(availability(&db, "a1b2c3d4e5", base + 1200, 86_400, 900).await.unwrap(), (1, 3));
    }

    #[tokio::test]
    async fn local_history_only_stores_changes() {
        let db = open_memory().await.unwrap();
        upsert_members(&db, members(), 1000).await.unwrap();
        let local = |t: Option<i64>| vec![("b2c3d4e5f6".to_string(), t), ("ffffffffff".to_string(), t)];
        let n_local = |db: &Db| {
            let db = db.clone();
            async move { recent_observations(&db, "b2c3d4e5f6", 100).await.unwrap().iter().filter(|o| o.source == "local").count() }
        };
        replace_local_seen(&db, local(Some(500)), 2000).await.unwrap();
        assert_eq!(n_local(&db).await, 1);
        // Same value in later queries: nothing is stored.
        replace_local_seen(&db, local(Some(500)), 2030).await.unwrap();
        replace_local_seen(&db, local(Some(500)), 2060).await.unwrap();
        assert_eq!(n_local(&db).await, 1);
        // Different value: new row.
        replace_local_seen(&db, local(Some(900)), 2090).await.unwrap();
        assert_eq!(n_local(&db).await, 2);
        // A node that stops appearing and comes back with the same value: counts as a change.
        replace_local_seen(&db, vec![], 2120).await.unwrap();
        replace_local_seen(&db, local(Some(900)), 2150).await.unwrap();
        assert_eq!(n_local(&db).await, 3);
        // A peer unknown to Central produces no history.
        assert!(recent_observations(&db, "ffffffffff", 10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_node_seen_locally_before_central_gets_its_first_local_observation() {
        let db = open_memory().await.unwrap();
        let n_local = |db: &Db| {
            let db = db.clone();
            async move { recent_observations(&db, "a1b2c3d4e5", 100).await.unwrap().iter().filter(|o| o.source == "local").count() }
        };
        // The local poller sees the node while Central does not list it yet: no history.
        replace_local_seen(&db, vec![("a1b2c3d4e5".to_string(), Some(500))], 1000).await.unwrap();
        assert_eq!(n_local(&db).await, 0);
        // Central lists it; the local value has not changed, but its first local observation must be stored.
        upsert_members(&db, members(), 1010).await.unwrap();
        replace_local_seen(&db, vec![("a1b2c3d4e5".to_string(), Some(500))], 1030).await.unwrap();
        assert_eq!(n_local(&db).await, 1);
        // And only once.
        replace_local_seen(&db, vec![("a1b2c3d4e5".to_string(), Some(500))], 1060).await.unwrap();
        assert_eq!(n_local(&db).await, 1);
    }

    #[tokio::test]
    async fn local_links_are_replaced_on_every_poll() {
        let db = open_memory().await.unwrap();
        assert_eq!(local_links(&db).await.unwrap(), (None, vec![]));
        let l = |id: &str, direct| LocalLink { device_id: id.into(), direct, latency_ms: Some(20), last_receive: Some(5) };
        replace_local_links(&db, Some("A1B2C3D4E5".into()), vec![l("b2c3d4e5f6", true), l("c3d4e5f6a7", false)], 10).await.unwrap();
        let (node, links) = local_links(&db).await.unwrap();
        assert_eq!(node.as_deref(), Some("a1b2c3d4e5"));
        assert_eq!(links.len(), 2);
        assert!(links[0].direct && !links[1].direct);
        replace_local_links(&db, None, vec![], 20).await.unwrap();
        assert_eq!(local_links(&db).await.unwrap(), (None, vec![]));
    }

    #[tokio::test]
    async fn a_local_poll_is_stored_all_or_nothing() {
        let db = open_memory().await.unwrap();
        upsert_members(&db, members(), 1000).await.unwrap();
        let link = LocalLink { device_id: "b2c3d4e5f6".into(), direct: true, latency_ms: Some(20), last_receive: Some(900) };
        store_local_poll(&db, Some("a1b2c3d4e5".into()), vec![("b2c3d4e5f6".into(), Some(900))], vec![link.clone()], 2000).await.unwrap();
        assert_eq!(local_links(&db).await.unwrap(), (Some("a1b2c3d4e5".into()), vec![link.clone()]));
        let local_rows = |db: &Db| {
            let db = db.clone();
            async move { recent_observations(&db, "b2c3d4e5f6", 100).await.unwrap().iter().filter(|o| o.source == "local").count() }
        };
        assert_eq!(local_rows(&db).await, 1);

        // The links cannot be written: the values and the history written before them in the same query roll back.
        db.call(|c| c.execute_batch("DROP TABLE local_links")).await.unwrap();
        assert!(store_local_poll(&db, None, vec![("b2c3d4e5f6".into(), Some(1500))], vec![], 2030).await.is_err());
        assert_eq!(get_node(&db, "b2c3d4e5f6").await.unwrap().unwrap().0.local_seen, Some(900));
        assert_eq!(local_rows(&db).await, 1);
        let node: Option<String> = db.call(|c| c.query_row("SELECT address FROM local_node", [], |r| r.get(0)).optional()).await.unwrap();
        assert_eq!(node.as_deref(), Some("a1b2c3d4e5"));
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
