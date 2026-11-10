// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Layout of the group graph. Pure and deterministic function: the same input always gives
//! the same drawing. All measures are integers in viewBox units.
//!
//! Each group is a bubble (rounded rectangle) with its nodes on an almost square grid.
//! Bubbles are placed in rows, left to right, in the received order; "no group" always goes last.

use crate::domain::Freshness;

pub const WIDTH: i32 = 960;
pub const MARGIN: i32 = 16;
pub const GAP: i32 = 16;
pub const CELL_W: i32 = 96;
pub const CELL_H: i32 = 76;
pub const PAD: i32 = 14;
pub const TITLE_H: i32 = 34;
pub const MIN_BUBBLE_W: i32 = 150;
pub const EMPTY_H: i32 = 30;
const TITLE_CHAR_W: i32 = 8;
const LABEL_CHARS: usize = 14;

// Information card shown on hover (or keyboard focus).
pub const TIP_PAD: i32 = 12;
pub const TIP_GAP: i32 = 8;
pub const TIP_ROW_H: i32 = 17;
pub const TIP_MIN_LABEL_COL: i32 = 100;
pub const TIP_MIN_W: i32 = 190;
const TIP_MAX_VALUE: usize = 40;
const TIP_MAX_NAME: usize = 28;
const TIP_EDGE: i32 = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct LNode {
    pub id: String,
    pub label: String,
    pub ago: String,
    pub fresh: Freshness,
    /// Rows (label, value) of the information card.
    pub details: Vec<(String, String)>,
    /// Whether this is the local zerotier-one node (origin of the edges).
    pub is_local: bool,
    /// Full text for screen readers (name, state relative to the threshold and the card data).
    pub aria: String,
}

/// Edge requested from the drawing, between two nodes by ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LEdge {
    pub from: String,
    pub to: String,
    /// Direct path (solid line) or no direct path (dashed line).
    pub direct: bool,
}

/// Already computed segment, between the marker borders of two nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub direct: bool,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    /// SVG path (`d` of a `<path>`): an arc, or a polyline with rounded corners if no arc avoids the other nodes.
    pub d: String,
    /// Points of the path that fall on other nodes, their labels or group titles (0 if it avoids everything).
    /// It is also 0 for an edge drawn after the work budget ran out, which was not checked at all.
    pub hits: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LGroup {
    /// `None` is the implicit "no group" group.
    pub key: Option<i64>,
    pub name: String,
    pub color: String,
    pub nodes: Vec<LNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlacedNode {
    pub id: String,
    pub label: String,
    pub full_label: String,
    pub ago: String,
    pub fresh: Freshness,
    /// Cell corner.
    pub x: i32,
    pub y: i32,
    /// Marker center.
    pub cx: i32,
    pub cy: i32,
    pub lx: i32,
    pub ly: i32,
    pub ay: i32,
    pub is_local: bool,
    pub aria: String,
    pub tip: Tip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TipRow {
    pub y: i32,
    pub label: String,
    pub value: String,
}

/// Information card of a node, already placed inside the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct Tip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub marker_x: i32,
    pub marker_y: i32,
    pub name: String,
    pub name_x: i32,
    pub name_y: i32,
    pub id_y: i32,
    pub divider_y: i32,
    pub label_x: i32,
    pub value_x: i32,
    pub rows: Vec<TipRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bubble {
    pub key: Option<i64>,
    pub name: String,
    pub title: String,
    pub color: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub count: usize,
    pub nodes: Vec<PlacedNode>,
    pub empty_x: i32,
    pub empty_y: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub bubbles: Vec<Bubble>,
    pub edges: Vec<Edge>,
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn isqrt_ceil(n: usize) -> usize {
    let mut r = 0;
    while r * r < n {
        r += 1;
    }
    r
}

fn chars(s: &str) -> i32 {
    s.chars().count() as i32
}

/// Places the card above the cell (or below if it does not fit) and within the canvas width.
fn build_tip(n: &LNode, cell_y: i32, cx: i32) -> Tip {
    let name = truncate(&n.label, TIP_MAX_NAME);
    let rows: Vec<(String, String)> = n.details.iter().map(|(l, v)| (l.clone(), truncate(v, TIP_MAX_VALUE))).collect();
    let name_w = 14 + 8 + chars(&name) * 8;
    let id_w = chars(&n.id) * 65 / 10;
    // The label column adapts to the longest label (matters when the interface is translated).
    let label_col = (rows.iter().map(|(l, _)| chars(l)).max().unwrap_or(0) * 62 / 10 + 16).max(TIP_MIN_LABEL_COL);
    let rows_w = label_col + rows.iter().map(|(_, v)| chars(v)).max().unwrap_or(0) * 66 / 10;
    let w = (2 * TIP_PAD + name_w.max(id_w).max(rows_w)).clamp(TIP_MIN_W, WIDTH - 2 * TIP_EDGE);
    let h = TIP_PAD + 36 + 8 + rows.len() as i32 * TIP_ROW_H + TIP_PAD - 2;

    let x = (cx - w / 2).clamp(TIP_EDGE, WIDTH - TIP_EDGE - w);
    let above = cell_y - h - TIP_GAP;
    let y = if above >= TIP_EDGE { above } else { cell_y + CELL_H + TIP_GAP };

    let divider_y = y + TIP_PAD + 36;
    Tip {
        x,
        y,
        w,
        h,
        marker_x: x + TIP_PAD + 5,
        marker_y: y + TIP_PAD + 8,
        name,
        name_x: x + TIP_PAD + 18,
        name_y: y + TIP_PAD + 12,
        id_y: y + TIP_PAD + 27,
        divider_y,
        label_x: x + TIP_PAD + 4,
        value_x: x + TIP_PAD + 4 + label_col,
        rows: rows
            .into_iter()
            .enumerate()
            .map(|(i, (label, value))| TipRow { y: divider_y + 16 + i as i32 * TIP_ROW_H, label, value })
            .collect(),
    }
}

pub fn layout(groups: &[LGroup]) -> Layout {
    layout_with_edges(groups, &[])
}

/// Radius (in viewBox units) left free at each end of an edge so it does not touch the marker.
const EDGE_GAP: f64 = 17.0;
/// Points evaluated along each curve to count collisions.
const CURVE_SAMPLES: usize = 48;
/// Candidate curvatures, in order of preference (the sign picks the side; positive is upwards).
/// The first one is the "natural" curvature; the following ones are tried if it hits other nodes.
const BULGES: [f64; 13] = [0.22, -0.22, 0.0, 0.12, -0.12, 0.38, -0.38, 0.55, -0.55, 0.8, -0.8, 1.1, -1.1];
const MAX_BULGE_PX: f64 = 260.0;

#[derive(Debug, Clone, Copy)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Rect {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
}

/// Zones an edge should not cross: the body of each node (marker and labels) and the title of each group.
/// The first element is the owner node ID (empty for titles).
fn obstacles(bubbles: &[Bubble]) -> Vec<(&str, Rect)> {
    let mut v = Vec::new();
    for b in bubbles {
        let title_w = (b.name.chars().count() as f64 + 5.0) * 8.0;
        v.push(("", Rect { x0: b.x as f64 + 10.0, y0: b.y as f64 + 8.0, x1: b.x as f64 + 14.0 + title_w, y1: b.y as f64 + 30.0 }));
        for n in &b.nodes {
            v.push((
                n.id.as_str(),
                Rect { x0: (n.x + 8) as f64, y0: (n.cy - 14) as f64, x1: (n.x + CELL_W - 8) as f64, y1: (n.ay + 4) as f64 },
            ));
        }
    }
    v
}

/// Control point of the quadratic curve between `p0` and `p2` for a curvature factor.
fn control_point(p0: (f64, f64), p2: (f64, f64), factor: f64) -> (f64, f64) {
    let (dx, dy) = (p2.0 - p0.0, p2.1 - p0.1);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / len, dy / len);
    // Normal pointing up (or to the right if the edge is almost vertical).
    let (mut nx, mut ny) = (uy, -ux);
    if ny > 0.0 || (ny.abs() < 0.2 && nx < 0.0) {
        (nx, ny) = (-nx, -ny);
    }
    let bulge = (len * factor.abs()).min(MAX_BULGE_PX) * factor.signum();
    ((p0.0 + p2.0) / 2.0 + nx * bulge, (p0.1 + p2.1) / 2.0 + ny * bulge)
}

/// How many curve points fall on foreign obstacles (or outside the canvas, which weighs more).
fn curve_collisions(p0: (f64, f64), q: (f64, f64), p2: (f64, f64), obs: &[(&str, Rect)], skip: [&str; 2], w: f64, h: f64) -> usize {
    let mut hits = 0;
    for i in 0..=CURVE_SAMPLES {
        let t = i as f64 / CURVE_SAMPLES as f64;
        let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
        let (x, y) = (a * p0.0 + b * q.0 + c * p2.0, a * p0.1 + b * q.1 + c * p2.1);
        if x < 4.0 || x > w - 4.0 || y < 4.0 || y > h - 4.0 {
            hits += 3;
        }
        if obs.iter().any(|(owner, r)| !skip.contains(owner) && r.contains(x, y)) {
            hits += 1;
        }
    }
    hits
}

/// Margin around obstacles for polyline routes, and corner rounding radius.
const ROUTE_MARGIN: f64 = 5.0;
const CORNER_RADIUS: f64 = 10.0;
/// Above this number of obstacles polyline routes are not computed (the cost grows with its square).
const ROUTE_MAX_OBSTACLES: usize = 160;
/// Work allowed to the edges of one layout, in elementary checks (a point or segment tested against an obstacle,
/// or a step of the shortest path search). It bounds the CPU time of a request whatever the size of the network;
/// once spent, the remaining edges are drawn with their first arc, without looking for a better one.
/// Measured with an edge from one node to every other: 15 nodes use about 0.3 million units and 40 nodes about 4.5 million,
/// so the drawing of a normal network does not depend on the budget; 150 nodes would need about 600 million.
const EDGE_WORK_BUDGET: u64 = 10_000_000;

/// Work counter of one layout. Deterministic: it counts checks, not time.
#[derive(Debug, Clone, Copy)]
struct Work {
    spent: u64,
    budget: u64,
}

impl Work {
    fn new(budget: u64) -> Self {
        Work { spent: 0, budget }
    }

    fn left(&self) -> bool {
        self.spent < self.budget
    }

    fn charge(&mut self, units: usize) {
        self.spent = self.spent.saturating_add(units as u64);
    }
}

fn seg_hits(a: (f64, f64), b: (f64, f64), r: &Rect) -> bool {
    // Liang-Barsky clipping against the rectangle interior (slightly shrunk: grazing the border does not count).
    const EPS: f64 = 0.5;
    let (x0, y0, x1, y1) = (r.x0 + EPS, r.y0 + EPS, r.x1 - EPS, r.y1 - EPS);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a.0 - x0), (dx, x1 - a.0), (-dy, a.1 - y0), (dy, y1 - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    t0 < t1
}

fn blocked(a: (f64, f64), b: (f64, f64), obs: &[(&str, Rect)], skip: [&str; 2], work: &mut Work) -> bool {
    for (owner, r) in obs {
        if skip.contains(owner) {
            continue;
        }
        work.charge(1);
        if seg_hits(a, b, r) {
            return true;
        }
    }
    false
}

/// What `route` needs from the obstacles, the same for every edge of a layout: the inflated rectangles and
/// the corners usable as vertices (not inside another obstacle or outside the canvas).
struct RouteMap<'a> {
    inflated: Vec<(&'a str, Rect)>,
    corners: Vec<(f64, f64)>,
}

impl<'a> RouteMap<'a> {
    fn new(obs: &[(&'a str, Rect)], w: f64, h: f64, work: &mut Work) -> Self {
        let inflated: Vec<(&str, Rect)> = obs
            .iter()
            .map(|(o, r)| (*o, Rect { x0: r.x0 - ROUTE_MARGIN, y0: r.y0 - ROUTE_MARGIN, x1: r.x1 + ROUTE_MARGIN, y1: r.y1 + ROUTE_MARGIN }))
            .collect();
        work.charge(4 * inflated.len() * inflated.len());
        let mut corners: Vec<(f64, f64)> = Vec::new();
        for (i, (_, r)) in inflated.iter().enumerate() {
            for c in [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)] {
                let inside_other = inflated
                    .iter()
                    .enumerate()
                    .any(|(j, (_, o))| j != i && c.0 > o.x0 + 0.5 && c.0 < o.x1 - 0.5 && c.1 > o.y0 + 0.5 && c.1 < o.y1 - 0.5);
                if !inside_other && c.0 >= 4.0 && c.0 <= w - 4.0 && c.1 >= 4.0 && c.1 <= h - 4.0 {
                    corners.push(c);
                }
            }
        }
        RouteMap { inflated, corners }
    }
}

/// Shortest path between `p0` and `p2` through the (inflated) obstacle corners. `None` if there is no path,
/// or if the work budget ran out before finding it.
fn route(p0: (f64, f64), p2: (f64, f64), map: &RouteMap, skip: [&str; 2], work: &mut Work) -> Option<Vec<(f64, f64)>> {
    // Nodes 0 = start, 1 = end, 2.. = corners.
    let mut pts = vec![p0, p2];
    pts.extend(&map.corners);
    let n = pts.len();
    let dist = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let mut best = vec![f64::INFINITY; n];
    let mut prev = vec![usize::MAX; n];
    let mut done = vec![false; n];
    best[0] = 0.0;
    for _ in 0..n {
        if !work.left() {
            return None;
        }
        work.charge(n);
        let Some(u) = (0..n).filter(|i| !done[*i] && best[*i].is_finite()).min_by(|a, b| best[*a].total_cmp(&best[*b]).then(a.cmp(b)))
        else {
            break;
        };
        done[u] = true;
        if u == 1 {
            break;
        }
        for v in 0..n {
            if done[v] || u == v {
                continue;
            }
            // The endpoints are inside their own nodes (ignored); corners are checked against everything.
            let skip_here = if u == 0 || v == 0 || u == 1 || v == 1 { skip } else { ["#", "#"] };
            let d = best[u] + dist(pts[u], pts[v]);
            if d < best[v] && !blocked(pts[u], pts[v], &map.inflated, skip_here, work) {
                best[v] = d;
                prev[v] = u;
            }
        }
    }
    if !done[1] {
        return None;
    }
    let mut path = vec![pts[1]];
    let mut cur = 1;
    while prev[cur] != usize::MAX {
        cur = prev[cur];
        path.push(pts[cur]);
    }
    path.reverse();
    Some(path)
}

/// Polyline with corners rounded by quadratic curves.
fn rounded_path(pts: &[(f64, f64)]) -> String {
    let f = |v: f64| v.round() as i64;
    let mut d = format!("M {} {}", f(pts[0].0), f(pts[0].1));
    for i in 1..pts.len() - 1 {
        let (a, v, b) = (pts[i - 1], pts[i], pts[i + 1]);
        let (la, lb) = (((a.0 - v.0).powi(2) + (a.1 - v.1).powi(2)).sqrt(), ((b.0 - v.0).powi(2) + (b.1 - v.1).powi(2)).sqrt());
        let r = CORNER_RADIUS.min(la / 2.0).min(lb / 2.0);
        let (ex, ey) = (v.0 + (a.0 - v.0) / la * r, v.1 + (a.1 - v.1) / la * r);
        let (xx, xy) = (v.0 + (b.0 - v.0) / lb * r, v.1 + (b.1 - v.1) / lb * r);
        d.push_str(&format!(" L {} {} Q {} {} {} {}", f(ex), f(ey), f(v.0), f(v.1), f(xx), f(xy)));
    }
    let last = pts[pts.len() - 1];
    d.push_str(&format!(" L {} {}", f(last.0), f(last.1)));
    d
}

/// Collisions of a polyline (without rounding) with the obstacles, checking each segment.
fn polyline_collisions(pts: &[(f64, f64)], obs: &[(&str, Rect)], skip: [&str; 2], work: &mut Work) -> usize {
    pts.windows(2).filter(|s| blocked(s[0], s[1], obs, skip, work)).count()
}

/// Computes the edges within `budget` units of work. Returns them with the work actually spent.
fn build_edges(bubbles: &[Bubble], edges: &[LEdge], width: i32, height: i32, budget: u64) -> (Vec<Edge>, u64) {
    let centers: std::collections::HashMap<&str, (i32, i32)> =
        bubbles.iter().flat_map(|b| &b.nodes).map(|n| (n.id.as_str(), (n.cx, n.cy))).collect();
    let obs = obstacles(bubbles);
    let mut work = Work::new(budget);
    // Built the first time an edge needs a polyline.
    let mut route_map: Option<RouteMap> = None;
    let mut sorted: Vec<&LEdge> = edges.iter().collect();
    sorted.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
    sorted.dedup_by(|a, b| a.from == b.from && a.to == b.to);
    let built = sorted
        .into_iter()
        .filter(|e| e.from != e.to)
        .filter_map(|e| {
            let (&(x1, y1), &(x2, y2)) = (centers.get(e.from.as_str())?, centers.get(e.to.as_str())?);
            let (dx, dy) = ((x2 - x1) as f64, (y2 - y1) as f64);
            let len = (dx * dx + dy * dy).sqrt();
            if len < 2.0 * EDGE_GAP + 4.0 {
                return None; // Too close to draw a visible segment.
            }
            let (ux, uy) = (dx / len, dy / len);
            let p0 = ((x1 as f64 + ux * EDGE_GAP).round(), (y1 as f64 + uy * EDGE_GAP).round());
            let p2 = ((x2 as f64 - ux * EDGE_GAP).round(), (y2 as f64 - uy * EDGE_GAP).round());
            let skip = [e.from.as_str(), e.to.as_str()];
            let (w, h) = (width as f64, height as f64);

            // 1) Arc: the first curvature in the list with the fewest collisions (stops as soon as one has none).
            // Without work left, the first one is used unchecked.
            let (mut best, mut best_cost) = (BULGES[0], usize::MAX);
            for f in BULGES {
                if !work.left() {
                    break;
                }
                work.charge((CURVE_SAMPLES + 1) * obs.len());
                let cost = curve_collisions(p0, control_point(p0, p2, f), p2, &obs, skip, w, h);
                if cost < best_cost {
                    (best, best_cost) = (f, cost);
                }
                if cost == 0 {
                    break;
                }
            }
            let q = control_point(p0, p2, best);
            let mut d = format!(
                "M {} {} Q {} {} {} {}",
                p0.0 as i64,
                p0.1 as i64,
                (q.0.round() as i64).clamp(0, width as i64),
                (q.1.round() as i64).clamp(0, height as i64),
                p2.0 as i64,
                p2.1 as i64
            );
            let mut hits = if best_cost == usize::MAX { 0 } else { best_cost };

            // 2) If every arc collides, route a polyline through the free gaps (while there is work left).
            if best_cost > 0 && best_cost != usize::MAX && obs.len() <= ROUTE_MAX_OBSTACLES && work.left() {
                let map = route_map.get_or_insert_with(|| RouteMap::new(&obs, w, h, &mut work));
                if let Some(path) = route(p0, p2, map, skip, &mut work) {
                    let path_hits = polyline_collisions(&path, &obs, skip, &mut work);
                    if path_hits < best_cost {
                        hits = path_hits;
                        d = rounded_path(&path);
                    }
                }
            }
            Some(Edge {
                from: e.from.clone(),
                to: e.to.clone(),
                direct: e.direct,
                x1: p0.0 as i32,
                y1: p0.1 as i32,
                x2: p2.0 as i32,
                y2: p2.1 as i32,
                d,
                hits,
            })
        })
        .collect();
    (built, work.spent)
}

pub fn layout_with_edges(groups: &[LGroup], edges: &[LEdge]) -> Layout {
    layout_with_budget(groups, edges, EDGE_WORK_BUDGET).0
}

/// `layout_with_edges` with an explicit work budget for the edges; also returns the work spent.
fn layout_with_budget(groups: &[LGroup], edges: &[LEdge], budget: u64) -> (Layout, u64) {
    // Order: groups with a key in the received order, "no group" last (and only if it has nodes).
    let ordered = groups.iter().filter(|g| g.key.is_some()).chain(groups.iter().filter(|g| g.key.is_none() && !g.nodes.is_empty()));

    let inner_w = WIDTH - 2 * MARGIN;
    let max_cols = ((inner_w - 2 * PAD) / CELL_W).max(1) as usize;

    struct Sized<'a> {
        g: &'a LGroup,
        cols: usize,
        w: i32,
        h: i32,
    }
    let sized: Vec<Sized> = ordered
        .map(|g| {
            let n = g.nodes.len();
            let cols = isqrt_ceil(n).clamp(1, max_cols);
            let rows = n.div_ceil(cols) as i32;
            let w = (cols as i32 * CELL_W + 2 * PAD).max(MIN_BUBBLE_W);
            let h = TITLE_H + 2 * PAD + if n == 0 { EMPTY_H } else { rows * CELL_H };
            Sized { g, cols, w, h }
        })
        .collect();

    let (mut x, mut y, mut row_h) = (MARGIN, MARGIN, 0);
    let mut bubbles = Vec::with_capacity(sized.len());
    for s in &sized {
        if x > MARGIN && x + s.w > WIDTH - MARGIN {
            y += row_h + GAP;
            x = MARGIN;
            row_h = 0;
        }
        let mut nodes: Vec<&LNode> = s.g.nodes.iter().collect();
        nodes.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        // Grid horizontally centered inside the bubble.
        let grid_w = s.cols as i32 * CELL_W;
        let gx = x + (s.w - grid_w) / 2;
        let gy = y + TITLE_H + PAD;
        let placed = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let (col, row) = ((i % s.cols) as i32, (i / s.cols) as i32);
                let (cx0, cy0) = (gx + col * CELL_W, gy + row * CELL_H);
                PlacedNode {
                    id: n.id.clone(),
                    label: truncate(&n.label, LABEL_CHARS),
                    full_label: n.label.clone(),
                    ago: n.ago.clone(),
                    fresh: n.fresh,
                    x: cx0,
                    y: cy0,
                    cx: cx0 + CELL_W / 2,
                    cy: cy0 + 20,
                    lx: cx0 + CELL_W / 2,
                    ly: cy0 + 50,
                    ay: cy0 + 64,
                    is_local: n.is_local,
                    aria: n.aria.clone(),
                    tip: build_tip(n, cy0, cx0 + CELL_W / 2),
                }
            })
            .collect();
        let max_title = ((s.w - 2 * PAD) / TITLE_CHAR_W).max(1) as usize;
        bubbles.push(Bubble {
            key: s.g.key,
            name: truncate(&s.g.name, max_title),
            title: s.g.name.clone(),
            color: s.g.color.clone(),
            x,
            y,
            w: s.w,
            h: s.h,
            count: s.g.nodes.len(),
            nodes: placed,
            empty_x: x + s.w / 2,
            empty_y: y + TITLE_H + PAD + EMPTY_H / 2 + 4,
        });
        x += s.w + GAP;
        row_h = row_h.max(s.h);
    }
    let mut height = if bubbles.is_empty() { 2 * MARGIN + 60 } else { y + row_h + MARGIN };
    // Cards that fall below the nodes of the last row must not end up outside the canvas.
    let tip_bottom = bubbles.iter().flat_map(|b| &b.nodes).map(|n| n.tip.y + n.tip.h + TIP_EDGE).max().unwrap_or(0);
    height = height.max(tip_bottom);
    let (edges, spent) = build_edges(&bubbles, edges, WIDTH, height, budget);
    (Layout { width: WIDTH, height, bubbles, edges }, spent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(i: usize) -> LNode {
        LNode {
            id: format!("{i:010x}"),
            label: format!("node-{}", (i * 7) % 13),
            ago: "5 min".into(),
            fresh: Freshness::Within,
            details: vec![("Status".into(), "authorized".into()), ("IPs".into(), "192.0.2.10, 192.0.2.11".into())],
            is_local: false,
            aria: String::new(),
        }
    }

    fn group(key: Option<i64>, name: &str, n: usize, offset: usize) -> LGroup {
        LGroup { key, name: name.into(), color: "#2563eb".into(), nodes: (0..n).map(|i| node(offset + i)).collect() }
    }

    fn sample() -> Vec<LGroup> {
        vec![
            group(Some(1), "Servers", 7, 0),
            group(Some(2), "Laptops", 1, 100),
            group(Some(3), "Empty", 0, 0),
            group(Some(4), "Cameras with a name far too long to fit", 30, 200),
            group(None, "No group", 4, 300),
            group(Some(5), "Other", 12, 400),
        ]
    }

    fn overlap(a: &Bubble, b: &Bubble) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn layout_is_deterministic() {
        assert_eq!(layout(&sample()), layout(&sample()));
    }

    #[test]
    fn node_order_within_a_group_does_not_matter() {
        let a = sample();
        let mut b = sample();
        for g in &mut b {
            g.nodes.reverse();
        }
        assert_eq!(layout(&a), layout(&b));
    }

    #[test]
    fn bubbles_do_not_overlap_and_stay_within_the_width() {
        let l = layout(&sample());
        for (i, a) in l.bubbles.iter().enumerate() {
            assert!(a.x >= MARGIN && a.x + a.w <= l.width - MARGIN, "{} outside the width", a.name);
            assert!(a.y >= MARGIN && a.y + a.h <= l.height - MARGIN + 1);
            for b in &l.bubbles[i + 1..] {
                assert!(!overlap(a, b), "{} and {} overlap", a.name, b.name);
            }
        }
    }

    #[test]
    fn nodes_stay_inside_their_bubble_and_do_not_overlap() {
        let l = layout(&sample());
        for b in &l.bubbles {
            assert_eq!(b.nodes.len(), b.count);
            for (i, n) in b.nodes.iter().enumerate() {
                assert!(n.x >= b.x && n.x + CELL_W <= b.x + b.w, "{}: node outside horizontally", b.name);
                assert!(n.y >= b.y + TITLE_H && n.y + CELL_H <= b.y + b.h, "{}: node outside vertically", b.name);
                for m in &b.nodes[i + 1..] {
                    let overlaps = n.x < m.x + CELL_W && m.x < n.x + CELL_W && n.y < m.y + CELL_H && m.y < n.y + CELL_H;
                    assert!(!overlaps);
                }
            }
        }
    }

    #[test]
    fn ungrouped_bubble_goes_last_and_only_if_it_has_nodes() {
        let l = layout(&sample());
        assert_eq!(l.bubbles.last().unwrap().key, None);
        assert_eq!(l.bubbles.iter().filter(|b| b.key.is_none()).count(), 1);
        let mut s = sample();
        s.retain(|g| g.key.is_some());
        s.push(group(None, "No group", 0, 0));
        assert!(layout(&s).bubbles.iter().all(|b| b.key.is_some()));
    }

    #[test]
    fn groups_keep_the_given_order_and_nodes_are_alphabetical() {
        let l = layout(&sample());
        let keys: Vec<_> = l.bubbles.iter().filter_map(|b| b.key).collect();
        assert_eq!(keys, [1, 2, 3, 4, 5]);
        let labels: Vec<_> = l.bubbles[0].nodes.iter().map(|n| n.full_label.to_lowercase()).collect();
        let mut sorted = labels.clone();
        sorted.sort();
        assert_eq!(labels, sorted);
    }

    #[test]
    fn size_grows_with_the_number_of_nodes() {
        let area = |n| {
            let l = layout(&[group(Some(1), "G", n, 0)]);
            l.bubbles[0].w * l.bubbles[0].h
        };
        assert!(area(0) < area(1) && area(1) <= area(4) && area(4) < area(16) && area(16) < area(64));
    }

    #[test]
    fn bubbles_flow_into_rows() {
        let g: Vec<_> = (0..6).map(|i| group(Some(i), "G", 9, 0)).collect();
        let l = layout(&g);
        let ys: std::collections::BTreeSet<_> = l.bubbles.iter().map(|b| b.y).collect();
        assert!(ys.len() > 1, "they must take up more than one row");
        assert!(l.height > l.bubbles[0].h + 2 * MARGIN);
    }

    #[test]
    fn long_titles_and_labels_are_truncated() {
        let l = layout(&sample());
        assert_eq!(
            l.bubbles.iter().find(|b| b.key == Some(4)).unwrap().name,
            "Cameras with a name far too long to fit",
            "it fits whole in a wide bubble"
        );
        let narrow = layout(&[group(Some(9), &"n".repeat(40), 1, 0)]);
        let long_title = &narrow.bubbles[0];
        assert!(long_title.name.ends_with('…') && long_title.name.chars().count() < long_title.title.chars().count());
        let v = layout(&[LGroup {
            key: Some(1),
            name: "G".into(),
            color: "#000".into(),
            nodes: vec![LNode {
                id: "a".into(),
                label: "x".repeat(40),
                ago: "".into(),
                fresh: Freshness::Old,
                details: vec![],
                is_local: false,
                aria: String::new(),
            }],
        }]);
        assert_eq!(v.bubbles[0].nodes[0].label.chars().count(), LABEL_CHARS);
    }

    #[test]
    fn cards_fit_the_canvas_and_do_not_change_the_layout() {
        let l = layout(&sample());
        for b in &l.bubbles {
            for n in &b.nodes {
                let t = &n.tip;
                assert!(t.x >= 0 && t.x + t.w <= l.width, "{}: card outside horizontally", n.id);
                assert!(t.y >= 0 && t.y + t.h <= l.height, "{}: card outside vertically", n.id);
                assert_eq!(t.rows.len(), 2);
                assert!(t.rows.windows(2).all(|r| r[1].y > r[0].y));
                // Each card sits next to its node: above or below the cell, never over the marker.
                assert!(t.y + t.h <= n.cy - 11 || t.y >= n.cy + 11, "{}: covers its own marker", n.id);
            }
        }
        // Without details the bubble geometry is the same (the card does not affect the layout).
        let mut bare = sample();
        for g in &mut bare {
            for n in &mut g.nodes {
                n.details.clear();
            }
        }
        let l2 = layout(&bare);
        let pos = |l: &Layout| l.bubbles.iter().map(|b| (b.x, b.y, b.w, b.h)).collect::<Vec<_>>();
        assert_eq!(pos(&l)[..pos(&l).len() - 1], pos(&l2)[..pos(&l2).len() - 1]);
    }

    #[test]
    fn card_goes_below_when_it_does_not_fit_above() {
        let l = layout(&[group(Some(1), "G", 1, 0)]);
        let n = &l.bubbles[0].nodes[0];
        assert!(n.tip.y > n.y, "there is no room above in the first row");
        assert!(n.tip.y + n.tip.h <= l.height);
    }

    fn ids_of(l: &Layout) -> Vec<String> {
        l.bubbles.iter().flat_map(|b| b.nodes.iter().map(|n| n.id.clone())).collect()
    }

    #[test]
    fn edges_connect_the_marker_borders() {
        let g = sample();
        let bare = layout(&g);
        let ids = ids_of(&bare);
        let hub = ids[0].clone();
        let edges: Vec<LEdge> =
            ids[1..8].iter().enumerate().map(|(i, to)| LEdge { from: hub.clone(), to: to.clone(), direct: i % 2 == 0 }).collect();
        let l = layout_with_edges(&g, &edges);
        assert_eq!(l.edges.len(), 7);
        let center = |id: &str| l.bubbles.iter().flat_map(|b| &b.nodes).find(|n| n.id == id).map(|n| (n.cx, n.cy)).unwrap();
        for e in &l.edges {
            let (a, b) = (center(&e.from), center(&e.to));
            let d = |p: (i32, i32), x: i32, y: i32| (((p.0 - x).pow(2) + (p.1 - y).pow(2)) as f64).sqrt();
            // Each end sits about 17 units from its node center (outside the marker of radius 11 to 12).
            assert!((d(a, e.x1, e.y1) - 17.0).abs() < 1.5, "{e:?}");
            assert!((d(b, e.x2, e.y2) - 17.0).abs() < 1.5, "{e:?}");
        }
        for e in &l.edges {
            assert!(e.d.starts_with("M "), "{e:?}");
        }
        // The layout of bubbles and nodes does not depend on the edges.
        assert_eq!(l.bubbles, bare.bubbles);
        // Deterministic.
        assert_eq!(layout_with_edges(&g, &edges), l);
    }

    /// Collisions of the "natural" curvature (the first candidate) for the same edge.
    fn natural_collisions(l: &Layout, e: &Edge) -> usize {
        let obs = obstacles(&l.bubbles);
        let (p0, p2) = ((e.x1 as f64, e.y1 as f64), (e.x2 as f64, e.y2 as f64));
        curve_collisions(p0, control_point(p0, p2, BULGES[0]), p2, &obs, [&e.from, &e.to], l.width as f64, l.height as f64)
    }

    #[test]
    fn edges_avoid_other_nodes_when_there_is_a_path() {
        // 3x3 grid with the local node in the middle of the left column.
        let g = vec![group(Some(1), "G", 9, 0)];
        let ids = ids_of(&layout(&g));
        let hub = ids[3].clone(); // row 1, column 0
        let edges: Vec<LEdge> =
            ids.iter().filter(|i| **i != hub).map(|to| LEdge { from: hub.clone(), to: to.clone(), direct: true }).collect();
        let l = layout_with_edges(&g, &edges);
        assert_eq!(l.edges.len(), 8);
        let (best, natural): (usize, usize) = l.edges.iter().fold((0, 0), |(a, b), e| (a + e.hits, b + natural_collisions(&l, e)));
        for e in &l.edges {
            assert!(e.hits <= natural_collisions(&l, e), "never worse than the natural curve: {e:?}");
        }
        assert!(natural > 0, "the case must have collisions with the natural curve");
        assert!(best < natural, "choosing the curvature must reduce the collisions ({best} versus {natural})");
        // The edge to the other end of the middle row must not cross the middle node.
        let far = l.edges.iter().find(|e| e.to == ids[5]).unwrap();
        assert_eq!(far.hits, 0, "{far:?}");
        assert!(l.edges.iter().all(|e| e.hits == 0), "in a grid with gaps every edge should avoid obstacles: {:?}", l.edges);
    }

    #[test]
    fn edges_with_missing_ends_duplicates_or_self_loops_are_skipped() {
        let g = sample();
        let ids = ids_of(&layout(&g));
        let e = |a: &str, b: &str| LEdge { from: a.into(), to: b.into(), direct: true };
        let l = layout_with_edges(
            &g,
            &[e(&ids[0], &ids[1]), e(&ids[0], &ids[1]), e(&ids[0], &ids[0]), e(&ids[0], "does-not-exist"), e("does-not-exist", &ids[1])],
        );
        assert_eq!(l.edges.len(), 1);
    }

    #[test]
    fn edge_order_does_not_depend_on_input_order() {
        let g = sample();
        let ids = ids_of(&layout(&g));
        let e = |i: usize| LEdge { from: ids[0].clone(), to: ids[i].clone(), direct: true };
        let a = layout_with_edges(&g, &[e(1), e(2), e(3)]);
        let b = layout_with_edges(&g, &[e(3), e(1), e(2)]);
        assert_eq!(a, b);
    }

    /// 150 nodes in five groups, with an edge from the first node to each of the others.
    fn big_network() -> (Vec<LGroup>, Vec<LEdge>) {
        let g: Vec<LGroup> = (0..5).map(|i| group(Some(i as i64 + 1), &format!("Group {i}"), 30, i * 30)).collect();
        let ids = ids_of(&layout(&g));
        let hub = ids[0].clone();
        let edges = ids[1..].iter().enumerate().map(|(i, to)| LEdge { from: hub.clone(), to: to.clone(), direct: i % 3 != 0 }).collect();
        (g, edges)
    }

    /// With the budget it took about a second in a debug build when measured; without it, about a minute.
    #[test]
    #[ignore = "measurement: run with `cargo test big_network_timing -- --ignored --nocapture`"]
    fn big_network_timing() {
        let (g, edges) = big_network();
        let start = std::time::Instant::now();
        let (l, spent) = layout_with_budget(&g, &edges, EDGE_WORK_BUDGET);
        eprintln!("150 nodes, {} edges, budget {EDGE_WORK_BUDGET}: spent {spent}, {:?}", l.edges.len(), start.elapsed());
        let start = std::time::Instant::now();
        let (_, spent) = layout_with_budget(&g, &edges, u64::MAX);
        eprintln!("150 nodes, no budget: spent {spent}, {:?}", start.elapsed());
    }

    /// 15 nodes in four groups; the edges go from one node to each of the others (most of them need a polyline).
    fn small_network() -> (Vec<LGroup>, Vec<LEdge>) {
        let g = vec![
            group(Some(1), "Servers", 7, 0),
            group(Some(2), "Laptops", 1, 100),
            group(Some(4), "Cameras", 4, 200),
            group(None, "No group", 3, 300),
        ];
        let ids = ids_of(&layout(&g));
        let hub = ids[9].clone();
        let edges = ids
            .iter()
            .filter(|i| **i != hub)
            .enumerate()
            .map(|(i, to)| LEdge { from: hub.clone(), to: to.clone(), direct: i % 2 == 0 })
            .collect();
        (g, edges)
    }

    /// Rows (target, path, hits) of `small_network` as drawn before the work budget existed.
    const SMALL_NETWORK_BEFORE_THE_BUDGET: [(&str, &str, usize); 14] = [
        ("0000000000", "M 655 84 L 630 70 Q 621 65 611 65 L 541 65 Q 531 65 521 65 L 139 65 Q 129 65 120 70 L 95 84", 0),
        ("0000000001", "M 655 87 L 627 129 Q 621 137 611 137 L 235 141 Q 225 141 216 145 L 191 157", 0),
        ("0000000002", "M 655 84 L 630 70 Q 621 65 611 65 L 235 65 Q 225 65 216 70 L 191 84", 0),
        ("0000000003", "M 655 87 L 627 129 Q 621 137 611 137 L 541 141 Q 531 141 521 142 L 287 157", 0),
        ("0000000004", "M 655 84 L 630 70 Q 621 65 611 65 L 388 65 Q 378 65 368 67 L 287 84", 0),
        ("0000000005", "M 656 88 L 627 129 Q 621 137 611 137 L 541 141 Q 531 141 522 144 L 324 210 Q 315 213 305 214 L 94 232", 0),
        ("0000000006", "M 655 86 L 627 129 Q 621 137 611 137 L 139 141 Q 129 141 120 145 L 95 158", 0),
        ("0000000064", "M 655 84 Q 548 37 440 84", 0),
        ("00000000c8", "M 672 101 Q 681 122 672 143", 0),
        ("00000000ca", "M 655 84 Q 624 70 593 84", 0),
        ("00000000cb", "M 659 95 Q 636 137 589 149", 0),
        ("000000012c", "M 658 93 L 627 129 Q 621 137 611 137 L 541 141 Q 531 141 523 147 L 188 381", 0),
        ("000000012d", "M 657 92 L 627 129 Q 621 137 611 137 L 541 141 Q 531 141 522 146 L 93 382", 0),
        ("000000012e", "M 658 93 L 627 129 Q 621 137 611 137 L 541 141 Q 531 141 524 148 L 226 436 Q 219 443 209 444 L 92 457", 0),
    ];

    #[test]
    fn a_small_network_is_drawn_as_before_the_work_budget() {
        let (g, edges) = small_network();
        let (l, spent) = layout_with_budget(&g, &edges, EDGE_WORK_BUDGET);
        let drawn: Vec<(&str, &str, usize)> = l.edges.iter().map(|e| (e.to.as_str(), e.d.as_str(), e.hits)).collect();
        assert_eq!(drawn, SMALL_NETWORK_BEFORE_THE_BUDGET);
        assert!(l.edges.iter().any(|e| e.d.contains(" L ")), "the case must need polylines");
        // Far from the limit, and the same as with no limit at all.
        assert!(spent < EDGE_WORK_BUDGET / 10, "{spent} units of work");
        assert_eq!(layout_with_budget(&g, &edges, u64::MAX).0, l);
    }

    #[test]
    fn the_work_budget_caps_the_edges_of_a_big_network() {
        // Only work units are checked here: wall-clock time depends on the machine (see `big_network_timing`).
        let (g, edges) = big_network();
        let (l, spent) = layout_with_budget(&g, &edges, EDGE_WORK_BUDGET);
        // The budget is checked between steps, so it can be overrun by the cost of one step (a few hundred thousand units).
        assert!(spent <= EDGE_WORK_BUDGET + 500_000, "{spent} units of work");
        assert!(spent >= EDGE_WORK_BUDGET, "the case must exhaust the budget ({spent})");
        // Every edge has a path, drawn either as a polyline or as its arc.
        assert_eq!(l.edges.len(), 149);
        assert!(l.edges.iter().all(|e| e.d.starts_with("M ") && (e.d.contains(" Q ") || e.d.contains(" L "))), "{:?}", l.edges);
        let polylines = l.edges.iter().filter(|e| e.d.contains(" L ")).count();
        assert!(polylines > 0 && polylines < l.edges.len(), "{polylines} polylines: some edges are routed, the rest use their arc");
        // Deterministic even when the budget runs out.
        assert_eq!(layout_with_budget(&g, &edges, EDGE_WORK_BUDGET).0, l);
    }

    #[test]
    fn with_no_work_left_every_edge_uses_its_first_arc() {
        let (g, edges) = big_network();
        for budget in [0, 1_000] {
            let (l, spent) = layout_with_budget(&g, &edges, budget);
            assert!(spent <= budget + 500_000, "{spent}");
            assert_eq!(l.edges.len(), 149);
            assert!(l.edges.iter().all(|e| e.d.starts_with("M ") && e.d.contains(" Q ")), "budget {budget}");
            assert!(l.bubbles == layout_with_budget(&g, &[], u64::MAX).0.bubbles, "the edges do not move the nodes");
        }
        // Without work, the arc is the natural one and it is not checked.
        let (l, spent) = layout_with_budget(&g, &edges, 0);
        assert_eq!(spent, 0);
        assert!(l.edges.iter().all(|e| e.hits == 0));
    }

    #[test]
    fn no_input_gives_a_valid_empty_canvas() {
        let l = layout(&[]);
        assert!(l.bubbles.is_empty() && l.height > 0 && l.width == WIDTH);
    }
}
