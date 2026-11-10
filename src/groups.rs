// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Manual groups of nodes. They are stored only in the app's own SQLite database.

use crate::db::Db;
use crate::sqlite::rusqlite::{self, OptionalExtension, params};

/// Fixed palette: (key stored in the database, color). The visible names are in `i18n`.
pub const PALETTE: &[(&str, &str)] = &[
    ("blue", "#2563eb"),
    ("violet", "#7c3aed"),
    ("pink", "#db2777"),
    ("orange", "#ea580c"),
    ("teal", "#0891b2"),
    ("brown", "#92400e"),
    ("gray", "#6b7280"),
    ("lime", "#65a30d"),
];

pub const MAX_NAME_CHARS: usize = 40;

/// Maximum number of groups: they are drawn as bubbles and listed in every selector of the table.
pub const MAX_GROUPS: i64 = 50;

#[derive(Debug, thiserror::Error)]
pub enum GroupError {
    #[error("the group name must be 1 to {MAX_NAME_CHARS} characters, with no control characters")]
    InvalidName,
    #[error("the color is not in the palette")]
    InvalidColor,
    #[error("there can be at most {MAX_GROUPS} groups")]
    TooMany,
    #[error("the group does not exist")]
    NotFound,
    #[error("database error: {0}")]
    Db(anyhow::Error),
}

fn db_err<E: Into<anyhow::Error>>(e: E) -> GroupError {
    GroupError::Db(e.into())
}

pub fn validate_name(raw: &str) -> Result<String, GroupError> {
    let name = raw.trim();
    let n = name.chars().count();
    if n == 0 || n > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(GroupError::InvalidName);
    }
    Ok(name.to_string())
}

pub fn validate_color(key: &str) -> Result<&'static str, GroupError> {
    PALETTE.iter().find(|(k, _)| *k == key).map(|(k, _)| *k).ok_or(GroupError::InvalidColor)
}

/// Hex color of a palette key (gray if the key does not exist).
pub fn color_hex(key: &str) -> &'static str {
    PALETTE.iter().find(|(k, _)| *k == key).map(|(_, hex)| *hex).unwrap_or("#6b7280")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub position: i64,
}

pub async fn list(db: &Db) -> Result<Vec<Group>, GroupError> {
    db.call(|conn| {
        let mut st = conn.prepare("SELECT id, name, color, position FROM groups ORDER BY position, id")?;
        st.query_map([], |r| Ok(Group { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, position: r.get(3)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()
    })
    .await
    .map_err(db_err)
}

/// Creates a group at the end of the order. Fails with `TooMany` once there are `MAX_GROUPS`.
pub async fn create(db: &Db, name: &str, color: &str) -> Result<i64, GroupError> {
    let name = validate_name(name)?;
    let color = validate_color(color)?;
    db.call(move |conn| {
        let tx = conn.transaction()?;
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0))?;
        if count >= MAX_GROUPS {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO groups (name, color, position) VALUES (?1, ?2, COALESCE((SELECT MAX(position) + 1 FROM groups), 0))",
            params![name, color],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok::<_, rusqlite::Error>(Some(id))
    })
    .await
    .map_err(db_err)?
    .ok_or(GroupError::TooMany)
}

/// Renames and/or recolors. With `None` the current value is kept.
pub async fn update(db: &Db, id: i64, name: Option<&str>, color: Option<&str>) -> Result<(), GroupError> {
    let name = name.map(validate_name).transpose()?;
    let color = color.map(validate_color).transpose()?;
    let changed = db
        .call(move |conn| {
            conn.execute("UPDATE groups SET name = COALESCE(?2, name), color = COALESCE(?3, color) WHERE id = ?1", params![id, name, color])
        })
        .await
        .map_err(db_err)?;
    if changed == 0 { Err(GroupError::NotFound) } else { Ok(()) }
}

/// Moves the group one position up or down. At either end it does nothing.
pub async fn move_group(db: &Db, id: i64, up: bool) -> Result<(), GroupError> {
    let found = db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let mut ids: Vec<i64> = {
                let mut st = tx.prepare("SELECT id FROM groups ORDER BY position, id")?;
                st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
            };
            let Some(i) = ids.iter().position(|g| *g == id) else {
                return Ok::<bool, rusqlite::Error>(false);
            };
            let j = if up { i.checked_sub(1) } else { (i + 1 < ids.len()).then_some(i + 1) };
            if let Some(j) = j {
                ids.swap(i, j);
            }
            for (pos, gid) in ids.iter().enumerate() {
                tx.execute("UPDATE groups SET position = ?1 WHERE id = ?2", params![pos as i64, gid])?;
            }
            tx.commit()?;
            Ok(true)
        })
        .await
        .map_err(db_err)?;
    if found { Ok(()) } else { Err(GroupError::NotFound) }
}

/// Deletes the group; its nodes become ungrouped (ON DELETE CASCADE on the assignment).
pub async fn delete(db: &Db, id: i64) -> Result<(), GroupError> {
    let changed = db.call(move |conn| conn.execute("DELETE FROM groups WHERE id = ?1", [id])).await.map_err(db_err)?;
    if changed == 0 { Err(GroupError::NotFound) } else { Ok(()) }
}

/// Assigns the node to a group (replacing the previous assignment) or leaves it ungrouped with `None`.
pub async fn assign(db: &Db, device_id: &str, group_id: Option<i64>) -> Result<(), GroupError> {
    let device_id = device_id.to_ascii_lowercase();
    db.call(move |conn| {
        let tx = conn.transaction()?;
        let res = match group_id {
            None => {
                tx.execute("DELETE FROM group_members WHERE device_id = ?1", [&device_id])?;
                Ok(())
            }
            Some(g) => {
                let exists: Option<i64> = tx.query_row("SELECT id FROM groups WHERE id = ?1", [g], |r| r.get(0)).optional()?;
                if exists.is_none() {
                    Err(())
                } else {
                    tx.execute(
                        "INSERT INTO group_members (device_id, group_id) VALUES (?1, ?2)
                         ON CONFLICT(device_id) DO UPDATE SET group_id = excluded.group_id",
                        params![device_id, g],
                    )?;
                    Ok(())
                }
            }
        };
        tx.commit()?;
        Ok::<_, rusqlite::Error>(res)
    })
    .await
    .map_err(db_err)?
    .map_err(|()| GroupError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::open_memory, repo, zt::central::Member};

    fn members() -> Vec<Member> {
        serde_json::from_str(include_str!("../tests/fixtures/central_members.json")).unwrap()
    }

    #[tokio::test]
    async fn create_list_and_validate() {
        let db = open_memory().await.unwrap();
        let a = create(&db, "  Servers ", "blue").await.unwrap();
        let b = create(&db, "Laptops", "pink").await.unwrap();
        let gs = list(&db).await.unwrap();
        assert_eq!(gs.iter().map(|g| (g.id, g.name.as_str(), g.position)).collect::<Vec<_>>(), [(a, "Servers", 0), (b, "Laptops", 1)]);

        assert!(matches!(create(&db, "   ", "blue").await, Err(GroupError::InvalidName)));
        assert!(matches!(create(&db, &"x".repeat(41), "blue").await, Err(GroupError::InvalidName)));
        assert!(create(&db, &"x".repeat(40), "blue").await.is_ok());
        assert!(matches!(create(&db, "a\nb", "blue").await, Err(GroupError::InvalidName)));
        assert!(matches!(create(&db, "ok", "#ff0000").await, Err(GroupError::InvalidColor)));
        assert!(matches!(create(&db, "ok", "").await, Err(GroupError::InvalidColor)));
        assert_eq!(list(&db).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn at_most_max_groups_can_be_created() {
        let db = open_memory().await.unwrap();
        for i in 0..MAX_GROUPS {
            create(&db, &format!("G{i}"), "blue").await.unwrap();
        }
        assert!(matches!(create(&db, "One more", "blue").await, Err(GroupError::TooMany)));
        assert_eq!(list(&db).await.unwrap().len(), MAX_GROUPS as usize);
        // Deleting one makes room again.
        let first = list(&db).await.unwrap()[0].id;
        delete(&db, first).await.unwrap();
        assert!(create(&db, "Again", "blue").await.is_ok());
    }

    #[tokio::test]
    async fn rename_recolor_and_reorder() {
        let db = open_memory().await.unwrap();
        let a = create(&db, "A", "blue").await.unwrap();
        let b = create(&db, "B", "pink").await.unwrap();
        let c = create(&db, "C", "gray").await.unwrap();
        update(&db, b, Some("Beta"), Some("lime")).await.unwrap();
        update(&db, c, None, Some("orange")).await.unwrap();
        let ids = |gs: Vec<Group>| gs.into_iter().map(|g| g.id).collect::<Vec<_>>();
        let gs = list(&db).await.unwrap();
        assert_eq!((gs[1].name.as_str(), gs[1].color.as_str(), gs[2].color.as_str()), ("Beta", "lime", "orange"));

        move_group(&db, c, true).await.unwrap();
        assert_eq!(ids(list(&db).await.unwrap()), [a, c, b]);
        move_group(&db, a, false).await.unwrap();
        assert_eq!(ids(list(&db).await.unwrap()), [c, a, b]);
        // At the ends nothing changes.
        move_group(&db, c, true).await.unwrap();
        move_group(&db, b, false).await.unwrap();
        assert_eq!(ids(list(&db).await.unwrap()), [c, a, b]);
        assert!(matches!(move_group(&db, 999, true).await, Err(GroupError::NotFound)));
        assert!(matches!(update(&db, 999, Some("x"), None).await, Err(GroupError::NotFound)));
    }

    #[tokio::test]
    async fn assign_move_and_unassign_node() {
        let db = open_memory().await.unwrap();
        repo::upsert_members(&db, members(), 1000).await.unwrap();
        let a = create(&db, "A", "blue").await.unwrap();
        let b = create(&db, "B", "pink").await.unwrap();
        assign(&db, "a1b2c3d4e5", Some(a)).await.unwrap();
        assign(&db, "b2c3d4e5f6", Some(a)).await.unwrap();
        let group_of = |nodes: &[crate::domain::NodeRow], id: &str| nodes.iter().find(|n| n.device_id == id).unwrap().group_id;
        let nodes = repo::list_nodes(&db).await.unwrap();
        assert_eq!(group_of(&nodes, "a1b2c3d4e5"), Some(a));
        assert_eq!(group_of(&nodes, "c3d4e5f6a7"), None);

        // One group per node: reassigning replaces.
        assign(&db, "a1b2c3d4e5", Some(b)).await.unwrap();
        assert_eq!(group_of(&repo::list_nodes(&db).await.unwrap(), "a1b2c3d4e5"), Some(b));
        assign(&db, "a1b2c3d4e5", None).await.unwrap();
        assert_eq!(group_of(&repo::list_nodes(&db).await.unwrap(), "a1b2c3d4e5"), None);
        assert!(matches!(assign(&db, "a1b2c3d4e5", Some(999)).await, Err(GroupError::NotFound)));
    }

    #[tokio::test]
    async fn deleting_a_group_leaves_its_nodes_ungrouped() {
        let db = open_memory().await.unwrap();
        repo::upsert_members(&db, members(), 1000).await.unwrap();
        let a = create(&db, "A", "blue").await.unwrap();
        let b = create(&db, "B", "pink").await.unwrap();
        assign(&db, "a1b2c3d4e5", Some(a)).await.unwrap();
        assign(&db, "b2c3d4e5f6", Some(b)).await.unwrap();
        delete(&db, a).await.unwrap();
        let nodes = repo::list_nodes(&db).await.unwrap();
        assert_eq!(nodes.iter().find(|n| n.device_id == "a1b2c3d4e5").unwrap().group_id, None);
        assert_eq!(nodes.iter().find(|n| n.device_id == "b2c3d4e5f6").unwrap().group_id, Some(b));
        assert_eq!(nodes.len(), 4, "the nodes still exist");
        assert!(matches!(delete(&db, a).await, Err(GroupError::NotFound)));
    }

    #[tokio::test]
    async fn node_missing_from_central_keeps_its_assignment() {
        let db = open_memory().await.unwrap();
        repo::upsert_members(&db, members(), 1000).await.unwrap();
        let a = create(&db, "A", "blue").await.unwrap();
        assign(&db, "a1b2c3d4e5", Some(a)).await.unwrap();

        let mut without = members();
        without.remove(0);
        repo::upsert_members(&db, without, 2000).await.unwrap();
        assert!(repo::list_nodes(&db).await.unwrap().iter().all(|n| n.device_id != "a1b2c3d4e5"));

        repo::upsert_members(&db, members(), 3000).await.unwrap();
        let nodes = repo::list_nodes(&db).await.unwrap();
        assert_eq!(nodes.iter().find(|n| n.device_id == "a1b2c3d4e5").unwrap().group_id, Some(a));
    }
}
