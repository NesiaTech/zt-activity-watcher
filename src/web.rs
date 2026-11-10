// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Web routes: full pages and HTMX fragments.

use crate::{
    config::Credit,
    domain::{Freshness, NodeRow, format_duration_param, is_device_id, parse_duration, plausible_seen},
    i18n::{Lang, Tr},
    repo,
    state::AppState,
};
use askama::Template;
use axum::{
    Extension, Router,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use std::time::Duration;

const HTMX: &str = include_str!("../assets/htmx.min.js");
const APP_CSS: &str = include_str!("../assets/app.css");
const APP_JS: &str = include_str!("../assets/app.js");
const ICON: &str = include_str!("../assets/icon.svg");
const LICENSE_MIT: &str = include_str!("../LICENSE-MIT");
const LICENSE_APACHE: &str = include_str!("../LICENSE-APACHE");
const LICENSE_HTMX: &str = include_str!("../assets/htmx.LICENSE");

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/nodes", get(nodes_table))
        .route("/nodes/{id}", get(node_detail))
        .route("/license", get(license_page))
        .route("/static/htmx.min.js", get(htmx))
        .route("/static/app.css", get(app_css))
        .route("/static/app.js", get(app_js))
        .route("/static/icon.svg", get(icon))
        // Browsers ask for this path on their own; the same icon answers it, so the console shows no 404.
        .route("/favicon.ico", get(icon))
        .merge(crate::graph::routes())
        // Layers run from the last one added (the outermost) to the first one.
        .layer(axum::middleware::from_fn(same_origin))
        .layer(axum::middleware::from_fn_with_state(state.clone(), lang_layer))
        .layer(axum::middleware::from_fn(fetch_metadata))
        .layer(axum::middleware::from_fn_with_state(state.clone(), allowed_host))
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

/// Content-Security-Policy of every response: scripts, styles, images and requests only from this origin,
/// no inline code or styles, no plugins, no `<base>` and no framing.
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
                       form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// Security headers on every response, rejections and static files included.
async fn security_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    use header::HeaderValue;
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    resp
}

/// Defence against DNS rebinding: whatever its method, a request is only served if its `Host` (or, when the
/// header is missing, the authority of an HTTP/2 request) is one of `Settings::allowed_hosts`, compared
/// without case. A foreign page whose name has been rebound to this address sends its own name as `Host`.
async fn allowed_host(State(state): State<AppState>, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = request_authority(&req);
    if host.is_some_and(|h| host_allowed(&state.settings.allowed_hosts, h)) {
        next.run(req).await
    } else {
        tracing::debug!("request rejected: Host not allowed");
        // This check runs before the language is chosen, so the short reply carries both languages.
        let text = format!("{} / {}", Tr(Lang::Es).err_host(), Tr(Lang::En).err_host());
        (StatusCode::BAD_REQUEST, text).into_response()
    }
}

/// The authority a request was sent to: its `Host` header or, when the header is missing (HTTP/2), the
/// authority of its URI. `None` if neither is there or `Host` is not valid text. Both `allowed_host` and
/// `same_origin` use it, so they always judge the same value.
fn request_authority(req: &axum::extract::Request) -> Option<&str> {
    match req.headers().get(header::HOST) {
        Some(v) => v.to_str().ok(),
        None => req.uri().authority().map(|a| a.as_str()),
    }
}

/// Resource isolation with Fetch Metadata: another site can make the browser send requests here (an `<img>`
/// pointing at `/graph`, a form), even if it cannot read the replies. A request marked `Sec-Fetch-Site:
/// cross-site` is only served when it is a top-level navigation (a link followed to this app); requests
/// without the header (older browsers, curl) and `same-origin`, `same-site` or `none` are not affected.
async fn fetch_metadata(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if cross_site_allowed(&req) {
        next.run(req).await
    } else {
        tracing::debug!("request rejected: cross-site and not a navigation");
        // Like the Host check, this runs before the language is chosen.
        let text = format!("{} / {}", Tr(Lang::Es).err_cross_site(), Tr(Lang::En).err_cross_site());
        (StatusCode::FORBIDDEN, text).into_response()
    }
}

fn cross_site_allowed(req: &axum::extract::Request) -> bool {
    use axum::http::Method;
    let h = req.headers();
    let value = |name: &str| h.get(name).map(|v| v.to_str().unwrap_or_default());
    if value("sec-fetch-site").is_none_or(|site| !site.eq_ignore_ascii_case("cross-site")) {
        return true;
    }
    matches!(*req.method(), Method::GET | Method::HEAD)
        && value("sec-fetch-mode").is_some_and(|m| m.eq_ignore_ascii_case("navigate"))
        && value("sec-fetch-dest").is_none_or(|d| d.eq_ignore_ascii_case("document"))
}

/// Whether `host` (`host[:port]`) is one of the allowed values, ignoring ASCII case.
pub fn host_allowed(allowed: &[String], host: &str) -> bool {
    allowed.iter().any(|a| a.eq_ignore_ascii_case(host))
}

/// Decides the language of each request and stores it in the extensions: `?lang=` (which also sets the cookie)
/// > `lang` cookie > `Accept-Language` > server default language.
async fn lang_layer(State(state): State<AppState>, mut req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let from_query = req
        .uri()
        .query()
        .and_then(|q| url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == "lang").map(|(_, v)| v.into_owned()))
        .and_then(|v| Lang::parse(&v));
    let headers = req.headers();
    let from_cookie = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|c| c.split(';').find_map(|p| p.trim().strip_prefix("lang=")))
        .and_then(Lang::parse);
    let from_header = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).and_then(Lang::from_accept_language);
    let lang = from_query.or(from_cookie).or(from_header).unwrap_or(state.settings.default_lang);
    req.extensions_mut().insert(lang);

    let mut resp = next.run(req).await;
    if let Some(chosen) = from_query {
        let cookie = format!("lang={}; Path=/; Max-Age=31536000; SameSite=Lax", chosen.code());
        if let Ok(v) = header::HeaderValue::from_str(&cookie) {
            resp.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    resp.headers_mut().append(header::VARY, header::HeaderValue::from_static("Accept-Language, Cookie"));
    resp
}

/// Defence against cross-site requests: every request that changes data must carry an `Origin`
/// (or, failing that, a `Referer`) whose host matches the authority of the request (see `request_authority`).
pub async fn same_origin(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    use axum::http::Method;
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let h = req.headers();
    let host = request_authority(&req);
    let source = h.get(header::ORIGIN).map(|v| v.to_str().ok()).or_else(|| h.get(header::REFERER).map(|v| v.to_str().ok())).flatten();
    let ok = match (source.and_then(authority_of), host) {
        (Some(a), Some(host)) => a.eq_ignore_ascii_case(host),
        _ => false,
    };
    if ok {
        next.run(req).await
    } else {
        let lang = req.extensions().get::<Lang>().copied().unwrap_or_default();
        (StatusCode::FORBIDDEN, Tr(lang).err_origin()).into_response()
    }
}

/// `host[:port]` of an Origin or Referer; `None` if it is not an http(s) URL (for example `null`).
fn authority_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let a = &rest[..end];
    (!a.is_empty() && !a.contains('@')).then_some(a)
}

/// Web layer error: the detail is logged and the client only gets a generic message.
pub struct AppError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        AppError(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!(error = %self.0, "internal error");
        (StatusCode::INTERNAL_SERVER_ERROR, "error interno / internal error").into_response()
    }
}

/// The footer credit in the page language: the default credit is translated, a custom one is shown as configured.
pub(crate) fn credit(state: &AppState, tr: Tr) -> Option<Credit> {
    let c = state.settings.credit.clone()?;
    Some(if c == Credit::default_credit() { Credit { before: tr.credit_made_in().into(), ..c } } else { c })
}

pub fn render<T: Template>(t: &T) -> Result<Html<String>, AppError> {
    Ok(Html(t.render()?))
}

/// Query parameters shared by the pages and fragments: the threshold (`max`), hidden edges (`edges=0`)
/// and the paused table refresh (`refresh=off`). Unknown or invalid values fall back to the defaults.
#[derive(Debug, Deserialize, Default)]
pub struct MaxQuery {
    pub max: Option<String>,
    pub edges: Option<String>,
    pub refresh: Option<String>,
}

impl MaxQuery {
    pub fn resolve(&self, default: Duration) -> Duration {
        self.max.as_deref().and_then(parse_duration).unwrap_or(default)
    }

    pub fn nav(&self, default: Duration) -> Nav {
        Nav { max: self.resolve(default), edges_on: self.edges.as_deref() != Some("0"), refresh_on: self.refresh.as_deref() != Some("off") }
    }
}

/// View preferences that links carry from page to page, so that switching view or language keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nav {
    pub max: Duration,
    /// Edges drawn in the graph (`edges=0` hides them).
    pub edges_on: bool,
    /// Periodic refresh of the table (`refresh=off` pauses it).
    pub refresh_on: bool,
}

impl Nav {
    pub fn max_param(&self) -> String {
        format_duration_param(self.max)
    }

    fn query(&self, edges_on: bool, refresh_on: bool) -> String {
        format!("max={}{}", self.max_param(), Self::flags_of(edges_on, refresh_on))
    }

    fn flags_of(edges_on: bool, refresh_on: bool) -> String {
        let mut flags = String::new();
        if !edges_on {
            flags.push_str("&edges=0");
        }
        if !refresh_on {
            flags.push_str("&refresh=off");
        }
        flags
    }

    /// `max=2h`, followed by the non-default preferences (`&edges=0`, `&refresh=off`).
    pub fn qs(&self) -> String {
        self.query(self.edges_on, self.refresh_on)
    }

    /// The non-default preferences alone, for links that set their own threshold.
    pub fn flags(&self) -> String {
        Self::flags_of(self.edges_on, self.refresh_on)
    }

    pub fn qs_toggle_edges(&self) -> String {
        self.query(!self.edges_on, self.refresh_on)
    }

    pub fn qs_toggle_refresh(&self) -> String {
        self.query(self.edges_on, !self.refresh_on)
    }
}

async fn htmx() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=86400")], HTMX)
}

/// The app's own files change with each version, so the browser revalidates them on every load.
async fn app_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], APP_CSS)
}

async fn app_js() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], APP_JS)
}

async fn icon() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "no-cache")], ICON)
}

pub struct NodeView {
    pub id: String,
    pub name: String,
    pub has_name: bool,
    pub ips: Vec<String>,
    pub status: &'static str,
    pub status_css: &'static str,
    pub agent: String,
    pub seen_text: String,
    pub seen_title: String,
    pub fresh_css: &'static str,
    pub fresh_label: &'static str,
    pub fresh_symbol: &'static str,
    pub local_text: String,
    pub group_id: Option<i64>,
    pub aria_group: String,
    /// Accessible name of the link to the detail: the visible ID first, then the node name.
    pub aria_link: String,
}

impl NodeView {
    pub fn in_group(&self, id: &i64) -> bool {
        self.group_id == Some(*id)
    }
}

pub struct GroupOption {
    pub id: i64,
    pub name: String,
}

pub struct TableView {
    pub nav: Nav,
    pub nodes: Vec<NodeView>,
    pub groups: Vec<GroupOption>,
    pub max_param: String,
    pub poll: PollStatus,
    /// Result of a group assignment, announced in the live region by `app.js`.
    pub notice: Option<String>,
}

pub fn status_css(s: Option<&str>) -> &'static str {
    match s {
        Some("authorized") => "ok",
        Some("not_authorized") => "warn",
        Some("rejected") => "bad",
        _ => "none",
    }
}

pub fn symbol(f: Freshness) -> &'static str {
    match f {
        Freshness::Within => "●",
        Freshness::Stale => "◐",
        Freshness::Old => "○",
        Freshness::Unknown => "?",
    }
}

/// An epoch in seconds as `YYYY-MM-DD HH:MM UTC`, or empty outside the years 0000 to 9999.
pub fn fmt_utc(ts: i64) -> String {
    jiff::civil::DateTime::constant(1970, 1, 1, 0, 0, 0, 0)
        .checked_add(jiff::SignedDuration::from_secs(ts))
        .ok()
        .filter(|d| d.year() >= 0)
        .map(|d| d.strftime("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// What the data of the local zerotier-one is worth in this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalData {
    /// The last local query succeeded.
    Fresh,
    /// Never queried, or the last query failed: older values are not shown.
    Unavailable,
    /// The local poller does not run in this process (`ZTAW_LOCAL_ENABLED=false`); data persisted by an
    /// earlier run is not shown either.
    Disabled,
}

impl LocalData {
    pub fn is_fresh(self) -> bool {
        self == LocalData::Fresh
    }

    /// Text of a "seen by this node" value. The local node does not see itself, so it is named as such.
    pub fn seen_text(self, tr: Tr, seen: Option<i64>, now: i64, is_local: bool) -> String {
        match self {
            LocalData::Fresh if is_local => tr.route_is_local().into(),
            LocalData::Fresh => tr.ago_text(seen, now),
            LocalData::Unavailable => tr.na().into(),
            LocalData::Disabled => tr.local_disabled().into(),
        }
    }
}

/// `local_node` is the address of the node this app runs next to (see `repo::local_node`).
pub(crate) fn node_view(tr: Tr, n: &NodeRow, now: i64, max_secs: i64, local: LocalData, local_node: Option<&str>) -> NodeView {
    let fresh = Freshness::of(n.last_seen_time, now, max_secs);
    NodeView {
        id: n.device_id.clone(),
        name: n.display_name().to_string(),
        has_name: !n.name.trim().is_empty(),
        ips: n.ips().into_iter().map(String::from).collect(),
        status: tr.status(n.status.as_deref()),
        status_css: status_css(n.status.as_deref()),
        agent: n.agent_version.clone().unwrap_or_else(|| "—".into()),
        // A time far in the future is shown as no data, like its freshness; the UTC title keeps the real value.
        seen_text: tr.ago_text(plausible_seen(n.last_seen_time, now), now),
        seen_title: n.last_seen_time.map(fmt_utc).unwrap_or_default(),
        fresh_css: fresh.css(),
        fresh_label: tr.freshness(fresh),
        fresh_symbol: symbol(fresh),
        local_text: local.seen_text(tr, n.local_seen, now, local_node == Some(n.device_id.as_str())),
        group_id: n.group_id,
        aria_group: tr.aria_group_of(n.display_name()),
        aria_link: tr.aria_node_link(&n.device_id, n.display_name()),
    }
}

/// State of both pollers, as one line of text for every page that shows polled data.
pub struct PollStatus {
    pub text: String,
    /// A poller failed or stopped: the data on the page may be out of date, so the line is shown as an error.
    pub warn: bool,
    pub local: LocalData,
}

impl PollStatus {
    pub fn css(&self) -> &'static str {
        if self.warn { "status error" } else { "status" }
    }
}

pub(crate) async fn poll_status(state: &AppState, tr: Tr, now: i64) -> anyhow::Result<PollStatus> {
    // A poller whose last attempt is too old has stopped, whatever its last result was.
    let stalled = |s: &repo::PollState, interval| now.saturating_sub(s.last_attempt_at) > repo::stale_after(interval);
    let central_interval = state.settings.central_interval;
    let (central, central_warn) = match repo::poll_state(&state.db, crate::poller::SOURCE_CENTRAL).await? {
        None => (tr.st_never().to_string(), false),
        Some(s) if stalled(&s, central_interval) => (tr.st_stalled(&tr.ago_text(Some(s.last_attempt_at), now)), true),
        Some(s) if s.healthy_at(now, central_interval) => (tr.st_ok(&tr.ago_text(s.last_ok_at, now)), false),
        Some(s) => (tr.st_failed(&tr.poll_error(&s.last_error.unwrap_or_default()), &tr.ago_text(s.last_ok_at, now)), true),
    };
    let (local_text, local, local_warn) = if !state.settings.local_enabled {
        (tr.st_local_disabled().to_string(), LocalData::Disabled, false)
    } else {
        let local_interval = state.settings.local_interval;
        match repo::poll_state(&state.db, crate::poller::SOURCE_LOCAL).await? {
            None => (tr.st_local_none().to_string(), LocalData::Unavailable, false),
            Some(s) if stalled(&s, local_interval) => {
                (tr.st_stalled(&tr.ago_text(Some(s.last_attempt_at), now)), LocalData::Unavailable, true)
            }
            Some(s) if s.healthy_at(now, local_interval) => (tr.st_ok(&tr.ago_text(s.last_ok_at, now)), LocalData::Fresh, false),
            Some(s) => (tr.st_local_err(&tr.poll_error(&s.last_error.unwrap_or_default())), LocalData::Unavailable, true),
        }
    };
    let text = format!("{}: {central}. {}: {local_text}.", tr.label_central(), tr.label_local());
    Ok(PollStatus { text, warn: central_warn || local_warn, local })
}

pub async fn table_view(state: &AppState, tr: Tr, nav: Nav) -> anyhow::Result<TableView> {
    let now = repo::now();
    let poll = poll_status(state, tr, now).await?;
    let max_secs = nav.max.as_secs() as i64;
    let nodes = repo::list_nodes(&state.db).await?;
    let local_node = repo::local_node(&state.db).await?;
    Ok(TableView {
        nav,
        nodes: nodes.iter().map(|n| node_view(tr, n, now, max_secs, poll.local, local_node.as_deref())).collect(),
        groups: crate::groups::list(&state.db).await?.into_iter().map(|g| GroupOption { id: g.id, name: g.name }).collect(),
        max_param: nav.max_param(),
        poll,
        notice: None,
    })
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    tr: Tr,
    credit: Option<Credit>,
    page: &'static str,
    max_param: String,
    nav: Nav,
    t: TableView,
}

#[derive(Template)]
#[template(path = "nodes_table.html")]
pub(crate) struct NodesTableTemplate {
    pub(crate) tr: Tr,
    pub(crate) t: TableView,
}

async fn index(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Query(q): Query<MaxQuery>,
) -> Result<Html<String>, AppError> {
    let (tr, nav) = (Tr(lang), q.nav(state.settings.default_max));
    let t = table_view(&state, tr, nav).await?;
    render(&IndexTemplate { tr, credit: credit(&state, tr), page: "table", max_param: t.max_param.clone(), nav, t })
}

async fn nodes_table(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Query(q): Query<MaxQuery>,
) -> Result<Html<String>, AppError> {
    let (tr, nav) = (Tr(lang), q.nav(state.settings.default_max));
    render(&NodesTableTemplate { tr, t: table_view(&state, tr, nav).await? })
}

pub struct AvailabilityView {
    pub window: &'static str,
    pub count: String,
    pub pct: String,
}

pub struct ObservationView {
    pub when: String,
    pub source: &'static str,
    pub seen: String,
    pub ip: String,
    pub status: &'static str,
    pub within: &'static str,
}

#[derive(Template)]
#[template(path = "node_detail.html")]
struct NodeDetailTemplate {
    tr: Tr,
    credit: Option<Credit>,
    page: &'static str,
    max_param: String,
    nav: Nav,
    node: NodeView,
    poll: PollStatus,
    present: bool,
    os: String,
    last_ip: String,
    avail: Vec<AvailabilityView>,
    observations: Vec<ObservationView>,
}

async fn node_detail(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<MaxQuery>,
) -> Result<Response, AppError> {
    let tr = Tr(lang);
    let not_found = || (StatusCode::NOT_FOUND, tr.err_node_not_found()).into_response();
    if !is_device_id(&id) {
        return Ok(not_found());
    }
    let Some((row, present)) = repo::get_node(&state.db, &id).await? else {
        return Ok(not_found());
    };
    let nav = q.nav(state.settings.default_max);
    let (max_secs, now) = (nav.max.as_secs() as i64, repo::now());
    let poll = poll_status(&state, tr, now).await?;
    let local_node = repo::local_node(&state.db).await?;

    let mut avail = Vec::new();
    for (window, secs) in [(tr.window_24h(), 86_400), (tr.window_7d(), 7 * 86_400)] {
        let (within, total) = repo::availability(&state.db, &row.device_id, now, secs, max_secs).await?;
        avail.push(AvailabilityView { window, count: tr.n_of_m(within, total), pct: tr.pct(within, total) });
    }
    let observations = repo::recent_observations(&state.db, &row.device_id, 50)
        .await?
        .into_iter()
        .map(|o| {
            let within = match (o.source.as_str(), o.last_seen_time) {
                ("central", Some(t)) => {
                    if o.observed_at - t <= max_secs {
                        tr.yes()
                    } else {
                        tr.no()
                    }
                }
                _ => "—",
            };
            ObservationView {
                when: fmt_utc(o.observed_at),
                source: if o.source == "central" { tr.source_central() } else { tr.source_local() },
                seen: o.last_seen_time.map(fmt_utc).unwrap_or_else(|| tr.no_data().into()),
                ip: o.last_seen_ip.unwrap_or_else(|| "—".into()),
                status: tr.status(o.status.as_deref()),
                within,
            }
        })
        .collect();

    render(&NodeDetailTemplate {
        tr,
        credit: credit(&state, tr),
        page: "detail",
        max_param: nav.max_param(),
        nav,
        node: node_view(tr, &row, now, max_secs, poll.local, local_node.as_deref()),
        poll,
        present,
        os: [row.os.as_deref(), row.arch.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" / "),
        last_ip: row.last_seen_ip.clone().unwrap_or_else(|| "—".into()),
        avail,
        observations,
    })
    .map(IntoResponse::into_response)
}

#[cfg(test)]
mod tests {
    use super::{MaxQuery, authority_of, fmt_utc, host_allowed};
    use std::time::Duration;

    #[test]
    fn fmt_utc_writes_minutes_in_utc() {
        assert_eq!(fmt_utc(1_794_327_659), "2026-11-10 16:20 UTC");
        assert_eq!(fmt_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(fmt_utc(253_402_300_799), "9999-12-31 23:59 UTC");
        assert_eq!(fmt_utc(253_402_300_800), "");
        assert_eq!(fmt_utc(-62_167_219_201), "");
        assert_eq!(fmt_utc(i64::MAX), "");
    }

    #[test]
    fn view_preferences_survive_in_the_links() {
        let q = |max: Option<&str>, edges: Option<&str>, refresh: Option<&str>| {
            MaxQuery { max: max.map(String::from), edges: edges.map(String::from), refresh: refresh.map(String::from) }
                .nav(Duration::from_secs(7200))
        };
        let plain = q(None, None, None);
        assert_eq!((plain.qs(), plain.flags()), ("max=2h".to_string(), String::new()));
        assert_eq!(plain.qs_toggle_edges(), "max=2h&edges=0");
        assert_eq!(plain.qs_toggle_refresh(), "max=2h&refresh=off");
        let both = q(Some("30m"), Some("0"), Some("off"));
        assert_eq!(both.qs(), "max=30m&edges=0&refresh=off");
        assert_eq!(both.flags(), "&edges=0&refresh=off");
        assert_eq!(both.qs_toggle_edges(), "max=30m&refresh=off");
        assert_eq!(both.qs_toggle_refresh(), "max=30m&edges=0");
        // Anything else keeps the defaults.
        let odd = q(Some("nonsense"), Some("1"), Some("on"));
        assert_eq!(odd.qs(), "max=2h");
    }

    #[test]
    fn host_matching_ignores_case_and_nothing_else() {
        let allowed = crate::config::allowed_hosts(&crate::config::DEFAULT_BIND, &["zt.example".into()]);
        assert!(host_allowed(&allowed, "127.0.0.1:8080"));
        assert!(host_allowed(&allowed, "LOCALHOST:8080"));
        assert!(host_allowed(&allowed, "[::1]:8080"));
        assert!(host_allowed(&allowed, "ZT.example"));
        assert!(!host_allowed(&allowed, "127.0.0.1"), "the port is part of the host");
        assert!(!host_allowed(&allowed, "127.0.0.1:8081"));
        assert!(!host_allowed(&allowed, "evil.example"));
        assert!(!host_allowed(&allowed, "localhost.:8080"));
        assert!(!host_allowed(&allowed, ""));
    }

    #[test]
    fn origin_authority() {
        assert_eq!(authority_of("http://127.0.0.1:8080"), Some("127.0.0.1:8080"));
        assert_eq!(authority_of("https://zt.example/page?x=1"), Some("zt.example"));
        assert_eq!(authority_of("null"), None);
        assert_eq!(authority_of("http://"), None);
        assert_eq!(authority_of("http://evil@127.0.0.1:8080"), None);
        assert_eq!(authority_of("ftp://x"), None);
    }
}

#[derive(Template)]
#[template(path = "license.html")]
struct LicenseTemplate {
    tr: Tr,
    credit: Option<Credit>,
    page: &'static str,
    nav: Nav,
    mit: &'static str,
    apache: &'static str,
    htmx: &'static str,
}

/// The license texts, embedded in the binary so that it carries them wherever it goes.
async fn license_page(
    State(state): State<AppState>,
    Extension(lang): Extension<Lang>,
    Query(q): Query<MaxQuery>,
) -> Result<Html<String>, AppError> {
    let (tr, nav) = (Tr(lang), q.nav(state.settings.default_max));
    render(&LicenseTemplate {
        tr,
        credit: credit(&state, tr),
        page: "license",
        nav,
        mit: LICENSE_MIT,
        apache: LICENSE_APACHE,
        htmx: LICENSE_HTMX,
    })
}
