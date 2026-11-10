// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Graph view ("/graph") and group editing with HTMX forms.

use crate::{
    domain::{Freshness, NodeRow, format_ago_short, is_device_id, plausible_seen},
    groups::{self, GroupError, PALETTE},
    i18n::{Lang, Tr},
    layout::{self, LGroup, LNode, Layout},
    repo,
    state::AppState,
    web::{AppError, LocalData, MaxQuery, Nav, NodesTableTemplate, PollStatus, fmt_utc, poll_status, render, table_view},
};
use askama::Template;
use axum::{
    Extension, Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use std::collections::HashMap;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/graph", get(page))
        .route("/groups", post(create_group))
        .route("/groups/{id}/edit", post(edit_group))
        .route("/groups/{id}/move-up", post(move_up))
        .route("/groups/{id}/move-down", post(move_down))
        .route("/groups/{id}/delete", post(delete_group))
        .route("/nodes/{id}/group", post(assign_node))
}

pub struct GroupView {
    pub id: i64,
    pub name: String,
    pub color_key: String,
    pub color_name: &'static str,
    pub hex: &'static str,
    /// Palette key for the swatch class (`sw-<key>` in `app.css`); gray for an unknown stored key.
    pub swatch: &'static str,
    pub count: usize,
    pub can_up: bool,
    pub can_down: bool,
    pub summary: String,
    pub aria_name: String,
    pub aria_color: String,
    pub aria_up: String,
    pub aria_down: String,
    pub aria_delete: String,
    pub confirm_delete: String,
}

pub struct ColorOption {
    pub key: &'static str,
    pub name: &'static str,
    pub hex: &'static str,
}

pub struct GraphArea {
    pub max_param: String,
    /// Query parameters for this view's forms and links (`max=2h` plus `&refresh=off` when set).
    pub qs: String,
    pub legend_within: String,
    /// State of the pollers, so the graph never shows out-of-date data without saying so.
    pub poll: PollStatus,
    pub error: Option<String>,
    /// Result of the last group operation, announced in the live region by `app.js`.
    pub notice: Option<String>,
    /// The error belongs to the "new group" form and is shown inside it, next to its fields.
    pub create_failed: bool,
    /// Values of the "new group" form: kept when creating fails, so the user does not type them again.
    pub new_name: String,
    pub new_color: String,
    /// The field that made the creation fail (`aria-invalid`; `app.js` moves the focus to it).
    pub new_name_invalid: bool,
    pub new_color_invalid: bool,
    pub groups: Vec<GroupView>,
    pub colors: Vec<ColorOption>,
    pub layout: Layout,
    pub summary: String,
    pub node_count: usize,
    pub ungrouped: usize,
    /// Accessible description of each node (the data of its card), by node ID.
    pub descs: HashMap<String, String>,
}

impl GraphArea {
    pub fn desc(&self, id: &str) -> &str {
        self.descs.get(id).map(String::as_str).unwrap_or_default()
    }
}

/// The rows of a node card as one sentence per row.
fn describe(details: &[(String, String)]) -> String {
    details.iter().map(|(l, v)| format!("{l}: {v}.")).collect::<Vec<_>>().join(" ")
}

#[derive(Template)]
#[template(path = "graph.html")]
struct GraphPage {
    tr: Tr,
    page: &'static str,
    max_param: String,
    nav: Nav,
    a: GraphArea,
}

#[derive(Template)]
#[template(path = "graph_area.html")]
struct GraphAreaTemplate {
    tr: Tr,
    a: GraphArea,
}

/// Data common to all the nodes of a single response.
#[derive(Clone, Copy)]
struct NodeCtx {
    tr: Tr,
    now: i64,
    max_secs: i64,
    local: LocalData,
}

fn lnode(cx: &NodeCtx, n: &NodeRow, group: &str) -> LNode {
    let NodeCtx { tr, now, max_secs, local } = *cx;
    // A time far in the future counts as no data, like its freshness.
    let plausible = plausible_seen(n.last_seen_time, now);
    let seen = match plausible {
        Some(t) => format!("{} · {}", tr.ago_text(Some(t), now), fmt_utc(t)),
        None => tr.no_data().to_string(),
    };
    let ips = n.ips();
    let ips = match ips.as_slice() {
        [] => "—".to_string(),
        [a] => a.to_string(),
        [a, b] => format!("{a}, {b}"),
        [a, rest @ ..] => tr.ips_more(a, rest.len()),
    };
    let system = [n.os.as_deref(), n.arch.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let version = match (n.agent_version.as_deref(), system.is_empty()) {
        (Some(v), true) => v.to_string(),
        (Some(v), false) => format!("{v} · {system}"),
        (None, false) => system,
        (None, true) => "—".to_string(),
    };
    let details = vec![
        (tr.tip_status().to_string(), tr.status(n.status.as_deref()).to_string()),
        (tr.tip_seen_ctrl().to_string(), seen),
        (tr.tip_seen_local().to_string(), local.seen_text(tr, n.local_seen, now)),
        (tr.tip_ips().to_string(), ips),
        (tr.tip_version().to_string(), version),
        (tr.tip_group().to_string(), group.to_string()),
    ];
    let fresh = Freshness::of(n.last_seen_time, now, max_secs);
    // A short accessible name; the card data goes to the description (`GraphArea::desc`).
    let aria = format!("{}, {}, {}", n.display_name(), tr.freshness(fresh), tr.ago_text(plausible, now));
    LNode {
        id: n.device_id.clone(),
        label: n.display_name().to_string(),
        ago: plausible.map(|t| format_ago_short(now - t)).unwrap_or_else(|| tr.no_data().into()),
        fresh,
        details,
        aria,
    }
}

pub async fn area(state: &AppState, tr: Tr, nav: Nav, error: Option<String>) -> Result<GraphArea, AppError> {
    let now = repo::now();
    let max_secs = nav.max.as_secs() as i64;
    let gs = groups::list(&state.db).await?;
    let nodes = repo::list_nodes(&state.db).await?;
    let poll = poll_status(state, tr, now).await?;
    let local = poll.local;
    let cx = NodeCtx { tr, now, max_secs, local };
    let group_names: HashMap<i64, &str> = gs.iter().map(|g| (g.id, g.name.as_str())).collect();

    let mut by_group: HashMap<Option<i64>, Vec<LNode>> = HashMap::new();
    let mut descs = HashMap::new();
    for n in &nodes {
        let group = n.group_id.and_then(|g| group_names.get(&g).copied()).unwrap_or(tr.no_group());
        let node = lnode(&cx, n, group);
        descs.insert(node.id.clone(), describe(&node.details));
        by_group.entry(n.group_id).or_default().push(node);
    }
    let mut lgroups: Vec<LGroup> = gs
        .iter()
        .map(|g| LGroup {
            key: Some(g.id),
            name: g.name.clone(),
            color: groups::color_hex(&g.color).to_string(),
            nodes: by_group.remove(&Some(g.id)).unwrap_or_default(),
        })
        .collect();
    let ungrouped = by_group.remove(&None).unwrap_or_default();
    let ungrouped_count = ungrouped.len();
    lgroups.push(LGroup { key: None, name: tr.no_group().into(), color: "#6b7280".into(), nodes: ungrouped });

    let counts: HashMap<i64, usize> = lgroups.iter().filter_map(|g| g.key.map(|k| (k, g.nodes.len()))).collect();
    let layout = layout::layout(&lgroups);
    let max_param = nav.max_param();
    let qs = nav.qs();

    let last = gs.len().saturating_sub(1);
    let group_views: Vec<GroupView> = gs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let hex = groups::color_hex(&g.color);
            let color_name = tr.color_name(&g.color);
            let count = counts.get(&g.id).copied().unwrap_or(0);
            GroupView {
                id: g.id,
                name: g.name.clone(),
                color_key: g.color.clone(),
                color_name,
                hex,
                swatch: groups::validate_color(&g.color).unwrap_or("gray"),
                count,
                can_up: i > 0,
                can_down: i < last,
                summary: tr.group_summary(color_name, count),
                aria_name: tr.aria_group_name(&g.name),
                aria_color: tr.aria_group_color(&g.name),
                aria_up: tr.aria_move_up(&g.name),
                aria_down: tr.aria_move_down(&g.name),
                aria_delete: tr.aria_delete(&g.name),
                confirm_delete: tr.confirm_delete(&g.name),
            }
        })
        .collect();

    let mut summary = tr.graph_summary(nodes.len(), gs.len(), ungrouped_count, &max_param);
    for g in &group_views {
        summary.push_str(&tr.graph_summary_group(&g.name, g.count));
    }

    let legend_within = tr.legend_within(&max_param);
    Ok(GraphArea {
        max_param,
        qs,
        legend_within,
        poll,
        error,
        notice: None,
        create_failed: false,
        new_name: String::new(),
        new_color: PALETTE[0].0.to_string(),
        new_name_invalid: false,
        new_color_invalid: false,
        groups: group_views,
        colors: PALETTE.iter().map(|(key, hex)| ColorOption { key, name: tr.color_name(key), hex }).collect(),
        layout,
        summary,
        node_count: nodes.len(),
        ungrouped: ungrouped_count,
        descs,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Query(q): Query<MaxQuery>,
) -> Result<Html<String>, AppError> {
    let tr = Tr(lang);
    let nav = q.nav(state.settings.default_max);
    let a = area(&state, tr, nav, None).await?;
    render(&GraphPage { tr, page: "graph", max_param: a.max_param.clone(), nav, a })
}

/// Turns the result of a group operation into the response fragment. `Ok` carries the text announced to
/// screen readers; `failed_create` is the form whose creation failed, to show it again as typed.
async fn respond(
    state: &AppState,
    tr: Tr,
    q: &MaxQuery,
    result: Result<String, GroupError>,
    failed_create: Option<&GroupForm>,
) -> Result<Response, AppError> {
    let nav = q.nav(state.settings.default_max);
    let (mut status, mut bad_name, mut bad_color) = (StatusCode::OK, false, false);
    let (notice, error) = match result {
        Ok(notice) => (Some(notice), None),
        Err(e @ (GroupError::InvalidName | GroupError::InvalidColor | GroupError::TooMany)) => {
            (bad_name, bad_color) = (matches!(e, GroupError::InvalidName), matches!(e, GroupError::InvalidColor));
            (None, Some(tr.group_error(&e).to_string()))
        }
        // The group was deleted meanwhile (from another tab): the reply keeps its 404 status but carries the
        // current group area, so the stale list is replaced (`app.js` swaps this reply).
        Err(GroupError::NotFound) => {
            status = StatusCode::NOT_FOUND;
            (None, Some(tr.err_group_gone().to_string()))
        }
        Err(GroupError::Db(e)) => return Err(e.into()),
    };
    let mut a = area(state, tr, nav, error).await?;
    a.notice = notice;
    if let (Some(f), true) = (failed_create, a.error.is_some() && status == StatusCode::OK) {
        a.create_failed = true;
        a.new_name = f.name.clone();
        a.new_color = f.color.clone();
        (a.new_name_invalid, a.new_color_invalid) = (bad_name, bad_color);
    }
    Ok((status, render(&GraphAreaTemplate { tr, a })?).into_response())
}

/// Name of a group by ID, for the announcements (`NotFound` if it does not exist).
async fn group_name(state: &AppState, id: i64) -> Result<String, GroupError> {
    groups::list(&state.db).await?.into_iter().find(|g| g.id == id).map(|g| g.name).ok_or(GroupError::NotFound)
}

#[derive(Deserialize)]
struct GroupForm {
    name: String,
    color: String,
}

async fn create_group(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Query(q): Query<MaxQuery>,
    Form(f): Form<GroupForm>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let r = groups::create(&state.db, &f.name, &f.color).await.map(|_| tr.notice_group_created(f.name.trim()));
    respond(&state, tr, &q, r, Some(&f)).await
}

async fn edit_group(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Query(q): Query<MaxQuery>,
    Form(f): Form<GroupForm>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let r = groups::update(&state.db, id, Some(&f.name), Some(&f.color)).await.map(|()| tr.notice_group_saved(f.name.trim()));
    respond(&state, tr, &q, r, None).await
}

async fn move_group(state: &AppState, tr: Tr, id: i64, up: bool) -> Result<String, GroupError> {
    groups::move_group(&state.db, id, up).await?;
    let gs = groups::list(&state.db).await?;
    let pos = gs.iter().position(|g| g.id == id).ok_or(GroupError::NotFound)?;
    Ok(tr.notice_group_moved(&gs[pos].name, pos + 1, gs.len()))
}

async fn move_up(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Query(q): Query<MaxQuery>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let r = move_group(&state, tr, id, true).await;
    respond(&state, tr, &q, r, None).await
}

async fn move_down(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Query(q): Query<MaxQuery>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let r = move_group(&state, tr, id, false).await;
    respond(&state, tr, &q, r, None).await
}

async fn delete_group(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<i64>,
    Query(q): Query<MaxQuery>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let r = match group_name(&state, id).await {
        Ok(name) => groups::delete(&state.db, id).await.map(|()| tr.notice_group_deleted(&name)),
        Err(e) => Err(e),
    };
    respond(&state, tr, &q, r, None).await
}

#[derive(Deserialize)]
struct AssignForm {
    /// Empty means "no group".
    #[serde(default)]
    group: String,
}

async fn assign_node(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Path(id): Path<String>,
    Query(q): Query<MaxQuery>,
    Form(f): Form<AssignForm>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let not_found = |m: &'static str| Ok((StatusCode::NOT_FOUND, m).into_response());
    let node = if is_device_id(&id) { repo::get_node(&state.db, &id).await? } else { None };
    let Some((node, _)) = node else {
        return not_found(tr.err_node_not_found());
    };
    let group = match f.group.trim() {
        "" => None,
        g => match g.parse::<i64>() {
            Ok(g) => Some(g),
            Err(_) => return Ok((StatusCode::BAD_REQUEST, tr.err_group_invalid()).into_response()),
        },
    };
    let assigned = match group {
        Some(g) => match group_name(&state, g).await {
            Ok(name) => groups::assign(&state.db, &id, Some(g)).await.map(|()| Some(name)),
            Err(e) => Err(e),
        },
        None => groups::assign(&state.db, &id, None).await.map(|()| None),
    };
    let group_name = match assigned {
        Ok(name) => name,
        Err(GroupError::NotFound) => return not_found(tr.err_group_not_found()),
        Err(GroupError::Db(e)) => return Err(e.into()),
        Err(e) => return Ok((StatusCode::BAD_REQUEST, tr.group_error(&e)).into_response()),
    };
    let nav = q.nav(state.settings.default_max);
    let mut t = table_view(&state, tr, nav).await?;
    t.notice = Some(tr.notice_node_grouped(node.display_name(), group_name.as_deref()));
    Ok(render(&NodesTableTemplate { tr, t })?.into_response())
}
