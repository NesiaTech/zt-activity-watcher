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
    /// Full text for screen readers (name, state relative to the threshold and the card data).
    pub aria: String,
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
    Layout { width: WIDTH, height, bubbles }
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

    #[test]
    fn no_input_gives_a_valid_empty_canvas() {
        let l = layout(&[]);
        assert!(l.bubbles.is_empty() && l.height > 0 && l.width == WIDTH);
    }
}
