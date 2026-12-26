//! What the camera shows: where each leaf goes on the screen and how it is drawn there.

use crate::camera::{Camera, View};
use crate::layout::{Gap, Layout, NodeId, Rect, Side, WindowId};

/// Between windows, and around them. Sizes here are before display scaling.
pub const GAP: f64 = 8.0;

/// A window smaller than this is only recognisable as an icon.
const ICON_BELOW: (f64, f64) = (110.0, 76.0);
/// How near the edge of the screen, or the rim of the Desktop, a drop docks along it.
const RIM: f64 = 24.0;
/// The outer part of a window where a drop docks beside it.
const EDGE_PART: f64 = 0.28;
/// From here inwards a drop shares the place as a tab. Between the two the window goes back, so
/// that neither happens by accident.
const TAB_PART: f64 = 0.34;
/// The height of a row of tabs, and the space between it and the window below it.
const STRIP: (f64, f64) = (30.0, 4.0);
/// In a place smaller than this there is no room for a row of tabs.
const STRIP_FROM: (f64, f64) = (240.0, 160.0);
/// The widest a tab gets.
const TAB: f64 = 220.0;
/// The size of the button that closes a tab, and the space to the right of it.
const CLOSE: (f64, f64) = (20.0, 6.0);
/// The narrowest tab that has one.
const CLOSE_FROM: f64 = 84.0;

pub struct Scene {
    pub area: Rect,
    /// Every leaf that takes space, with its place on the screen. Leaves out of view are included,
    /// with places outside `area`, so that they can be animated in and out.
    pub leaves: Vec<(NodeId, Rect)>,
    pub gaps: Vec<Gap>,
    /// The rows of tabs, along the top of the leaves that have more than one.
    pub strips: Vec<(NodeId, Rect)>,
    /// The display scale, 1.0 at 100%.
    dpi: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// There is room for the window itself.
    Real,
    /// A picture of the window, drawn at this scale.
    Picture {
        scale: f64,
    },
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drop {
    /// Along a whole edge of what the camera shows.
    Edge(Side),
    Beside(NodeId, Side),
    /// As a tab, in a place that has a window already.
    Tab(NodeId),
    Float,
}

impl Scene {
    /// Lay out the tree so that `at` fills `area`.
    pub fn new(layout: &Layout, at: NodeId, area: Rect, dpi: f64) -> Self {
        let gap = GAP * dpi;
        let unit = Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        let at = layout.sole(at);
        let part = layout.rect_of(at, unit).unwrap_or(unit);
        // Leaves give up half a gap on every side. A leaf on its own gets that back.
        let is_leaf = layout.axis(at).is_none();
        let inner = area.inset(if is_leaf { -gap / 2.0 } else { gap / 2.0 });
        let (w, h) = (inner.w / part.w, inner.h / part.h);
        let whole = Rect {
            x: inner.x - part.x * w,
            y: inner.y - part.y * h,
            w,
            h,
        };
        let mut leaves = layout.leaves(whole);
        leaves.iter_mut().for_each(|(_, r)| *r = r.inset(gap / 2.0));
        let has_strip = |(id, r): &&(NodeId, Rect)| {
            layout.tabs(*id).len() > 1 && r.w >= STRIP_FROM.0 * dpi && r.h >= STRIP_FROM.1 * dpi
        };
        let strip = |&(id, r): &(NodeId, Rect)| {
            let h = STRIP.0 * dpi;
            (id, Rect { h, ..r })
        };
        Scene {
            area,
            strips: leaves.iter().filter(has_strip).map(strip).collect(),
            leaves,
            gaps: layout.gaps(whole),
            dpi,
        }
    }

    /// The place of a leaf, and the part of it that is for the window.
    pub fn place(&self, id: NodeId) -> Option<(Rect, Rect)> {
        let (_, r) = *self.leaves.iter().find(|(leaf, _)| *leaf == id)?;
        let top = (STRIP.0 + STRIP.1) * self.dpi;
        let below = Rect {
            y: r.y + top,
            h: r.h - top,
            ..r
        };
        let has_strip = self.strips.iter().any(|(leaf, _)| *leaf == id);
        Some((r, if has_strip { below } else { r }))
    }

    /// Every tab that shows, in a strip that does.
    pub fn tabs(&self, layout: &Layout) -> Vec<(WindowId, Rect)> {
        let mut out = Vec::new();
        for (id, strip) in &self.strips {
            let windows = layout.tabs(*id);
            let w = (strip.w / windows.len() as f64).min(TAB * self.dpi);
            for (i, window) in windows.into_iter().enumerate() {
                let x = strip.x + i as f64 * w;
                out.push((window, Rect { x, w, ..*strip }));
            }
        }
        out
    }

    /// Where a tab is while it is dragged along its row, with its left side at `x`, and which place
    /// in the row that is.
    pub fn slide(&self, layout: &Layout, window: WindowId, x: f64) -> Option<(Rect, usize)> {
        let leaf = layout.node_of(window)?;
        let (_, strip) = *self.strips.iter().find(|(id, _)| *id == leaf)?;
        let tabs = self.tabs(layout);
        let (_, tab) = *tabs.iter().find(|(w, _)| *w == window)?;
        let count = layout.tabs(leaf).len();
        let x = x.min(strip.x + (count - 1) as f64 * tab.w).max(strip.x);
        let place = ((x - strip.x) / tab.w).round() as usize;
        Some((Rect { x, ..tab }, place))
    }

    /// Where a window dropped at `point` lands. None when it should go back where it was.
    pub fn drop_at(&self, layout: &Layout, point: (f64, f64)) -> Option<Drop> {
        if !self.area.contains(point) {
            return None;
        }
        let rim = RIM * self.dpi;
        let (side, distance) = nearest_side(self.area, point);
        if distance < rim {
            return Some(Drop::Edge(side));
        }
        let reach = |r: &Rect| r.inset(-GAP * self.dpi / 2.0);
        let &(id, r) = self.leaves.iter().find(|(_, r)| reach(r).contains(point))?;
        if id == layout.desktop() {
            let (side, distance) = nearest_side(r, point);
            return Some(if distance < rim {
                Drop::Beside(id, side)
            } else {
                Drop::Float
            });
        }
        if self.strips.iter().any(|(_, r)| r.contains(point)) {
            return Some(Drop::Tab(id));
        }
        // Compare distances as parts of the window, so wide and tall windows feel the same.
        let unit = Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        let (side, part) = nearest_side(unit, ((point.0 - r.x) / r.w, (point.1 - r.y) / r.h));
        match part {
            p if p < EDGE_PART => Some(Drop::Beside(id, side)),
            p if p >= TAB_PART => Some(Drop::Tab(id)),
            _ => None,
        }
    }
}

/// Dock `window`, which is not docked yet, where it was dropped, and keep it in view.
pub fn drop_window(layout: &mut Layout, camera: &mut Camera, window: WindowId, spot: Drop) {
    let before = layout.clone();
    let view = layout.sole(camera.at());
    match spot {
        Drop::Beside(node, side) if node != view => {
            layout.dock(window, node, side);
            camera.follow(&before, layout);
        }
        // Beside the only thing in view is along the edge of the view.
        Drop::Beside(_, side) | Drop::Edge(side) => {
            let group = layout.dock_beside_group(window, view, side);
            camera.follow(&before, layout);
            camera.widen(group);
        }
        Drop::Tab(node) => layout.add_tab(window, node),
        Drop::Float => {}
    }
}

/// Undocking a window that is dragged ends the views of its own place. After it is dropped, they
/// show its new one. `was` is the layout and camera from before the drag.
pub fn keep_views(was: (&Layout, &Camera), layout: &Layout, camera: &mut Camera, window: WindowId) {
    let moved = |id: NodeId| match layout.node_of(window) {
        Some(new) if was.0.node_of(window) == Some(id) && !layout.has(id) => new,
        _ => id,
    };
    let views = was.1.views.iter().filter_map(|v| {
        let now = camera.views.iter().find(|now| now.name == v.name);
        let moved = || Some(moved(v.node)).filter(|&id| layout.has(id));
        let node = now.map(|now| now.node).or_else(moved)?;
        Some(View { node, ..v.clone() })
    });
    camera.views = views.collect();
}

fn nearest_side(r: Rect, (x, y): (f64, f64)) -> (Side, f64) {
    [
        (Side::Left, x - r.x),
        (Side::Right, r.right() - x),
        (Side::Top, y - r.y),
        (Side::Bottom, r.bottom() - y),
    ]
    .into_iter()
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .expect("four sides")
}

/// Where to click to close a tab. A narrow one has no room for that.
pub fn close_button(tab: Rect, dpi: f64) -> Option<Rect> {
    let (size, space) = (CLOSE.0 * dpi, CLOSE.1 * dpi);
    (tab.w >= CLOSE_FROM * dpi).then(|| Rect {
        x: tab.right() - space - size,
        y: tab.y + (tab.h - size) / 2.0,
        w: size,
        h: size,
    })
}

/// The size of the real window behind a picture that is drawn at `scale`. It has the shape of the
/// picture, but it is no larger than the screen, unless its app wants it to be.
pub fn behind_picture(place: Rect, min: (f64, f64), area: Rect, scale: f64) -> (f64, f64) {
    let (w, h) = (place.w / scale, place.h / scale);
    (w.min(area.w).max(min.0), h.min(area.h).max(min.1))
}

/// Move a window until all of it is in `area`. Apps don't draw what is off the screen, and that
/// would show in their pictures. One that is too large sticks out on the right and at the bottom,
/// or on the other side if only that one has no monitor beside it.
pub fn on_screen(r: Rect, area: Rect, monitors: &[Rect]) -> Rect {
    let is_taken = |x: f64, y: f64| monitors.iter().any(|m| m.contains((x, y)));
    let (cx, cy) = area.center();
    let near = 2.0;
    let is_left = r.w > area.w && is_taken(area.right() + near, cy) && !is_taken(area.x - near, cy);
    let is_up = r.h > area.h && is_taken(cx, area.bottom() + near) && !is_taken(cx, area.y - near);
    let fit = |at: f64, size: f64, from: f64, to: f64, is_before: bool| {
        let last = to - size;
        if is_before {
            last
        } else {
            at.min(last).max(from)
        }
    };
    Rect {
        x: fit(r.x, r.w, area.x, area.right(), is_left),
        y: fit(r.y, r.h, area.y, area.bottom(), is_up),
        ..r
    }
}

/// How to draw a window that is usable from `min` up, in `place`.
pub fn fit(place: Rect, min: (f64, f64), dpi: f64) -> Fit {
    let scale = (place.w / min.0).min(place.h / min.1);
    if scale >= 1.0 {
        Fit::Real
    } else if place.w < ICON_BELOW.0 * dpi || place.h < ICON_BELOW.1 * dpi {
        Fit::Icon
    } else {
        Fit::Picture { scale }
    }
}

/// Where a floating window goes when the Desktop is shown in `pane`, and at what scale. `home` is
/// its place when the Desktop fills `area`.
pub fn float_place(home: Rect, area: Rect, pane: Rect) -> (Rect, f64) {
    if pane == area {
        return (home, 1.0);
    }
    let scale = (pane.w / home.w).min(pane.h / home.h).min(1.0);
    let (w, h) = (home.w * scale, home.h * scale);
    let (cx, cy) = home.center();
    let x = pane.x + (cx - area.x) / area.w * pane.w - w / 2.0;
    let y = pane.y + (cy - area.y) / area.h * pane.h - h / 2.0;
    let x = x.min(pane.right() - w).max(pane.x);
    let y = y.min(pane.bottom() - h).max(pane.y);
    (Rect { x, y, w, h }, scale)
}

/// The home of a floating window that the user moved to `placed` while the Desktop was in `pane`.
/// It is always on the screen, also when most of the window hung over the edge of the pane.
pub fn float_home(placed: Rect, area: Rect, pane: Rect) -> Rect {
    if pane == area {
        return placed;
    }
    let (cx, cy) = placed.center();
    let x = area.x + (cx - pane.x) / pane.w * area.w - placed.w / 2.0;
    let y = area.y + (cy - pane.y) / pane.h * area.h - placed.h / 2.0;
    let x = x.min(area.right() - placed.w).max(area.x);
    let y = y.min(area.bottom() - placed.h).max(area.y);
    Rect { x, y, ..placed }
}
