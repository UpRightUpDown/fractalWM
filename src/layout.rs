//! The tree of docked windows. A split holds children side by side, and a child can be another
//! split, which is all that nesting is. One leaf is always the Desktop, where windows float.

pub type WindowId = isize;
pub type NodeId = u32;

/// The smallest part of a split that dragging a gap can leave a child with.
const MIN_SHARE: f64 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// The point in here that is nearest to another one.
    pub fn nearest(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let x = x.min(self.right() - 1.0).max(self.x);
        (x, y.min(self.bottom() - 1.0).max(self.y))
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    pub fn inset(&self, by: f64) -> Rect {
        Rect {
            x: self.x + by,
            y: self.y + by,
            w: (self.w - 2.0 * by).max(0.0),
            h: (self.h - 2.0 * by).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Children sit left to right.
    Row,
    /// Children sit top to bottom.
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub fn axis(self) -> Axis {
        match self {
            Side::Left | Side::Right => Axis::Row,
            Side::Top | Side::Bottom => Axis::Column,
        }
    }

    /// Whether this side comes after what it is beside, in reading order.
    pub fn is_after(self) -> bool {
        matches!(self, Side::Right | Side::Bottom)
    }
}

/// The line between two neighbours in a split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub split: NodeId,
    /// The child before the gap.
    pub index: usize,
    pub axis: Axis,
    /// Where the line runs. Its size across the axis is zero.
    pub line: Rect,
    /// The length of the whole split along its axis.
    pub span: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    id: NodeId,
    kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Desktop,
    /// One window, or several that share a place as tabs. `front` is the one that shows. When that
    /// one is hidden, a neighbour shows in its place.
    Stack {
        tabs: Vec<Tab>,
        front: usize,
    },
    Split {
        axis: Axis,
        children: Vec<Child>,
    },
}

/// A window in a layout. A hidden one keeps its place and takes no space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tab {
    pub window: WindowId,
    pub hidden: bool,
}

/// A layout as plain data, to save it and to build it again.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Desktop,
    Stack {
        tabs: Vec<Tab>,
        front: usize,
    },
    Split {
        axis: Axis,
        children: Vec<(f64, Shape)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Child {
    share: f64,
    node: Node,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    root: Node,
    desktop: NodeId,
    next: NodeId,
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

impl Layout {
    pub fn new() -> Self {
        Layout {
            root: Node {
                id: 0,
                kind: Kind::Desktop,
            },
            desktop: 0,
            next: 1,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root.id
    }

    pub fn desktop(&self) -> NodeId {
        self.desktop
    }

    pub fn has(&self, id: NodeId) -> bool {
        self.root.find(id).is_some()
    }

    /// Whether a node is here and takes space.
    pub fn shows(&self, id: NodeId) -> bool {
        self.root.find(id).is_some_and(Node::shows)
    }

    pub fn node_of(&self, window: WindowId) -> Option<NodeId> {
        let mut found = None;
        self.root.each_leaf(&mut |n| {
            if n.tabs().iter().any(|t| t.window == window) {
                found = Some(n.id);
            }
        });
        found
    }

    /// The window that shows in a leaf.
    pub fn window_of(&self, id: NodeId) -> Option<WindowId> {
        self.root.find(id)?.window()
    }

    /// Every docked window, in reading order, minimised ones included.
    pub fn windows(&self) -> Vec<WindowId> {
        self.windows_in(self.root.id)
    }

    pub fn windows_in(&self, id: NodeId) -> Vec<WindowId> {
        let mut out = Vec::new();
        if let Some(n) = self.root.find(id) {
            n.each_leaf(&mut |n| out.extend(n.tabs().iter().map(|t| t.window)));
        }
        out
    }

    /// The windows that share a leaf and are not hidden, in the order of their tabs.
    pub fn tabs(&self, id: NodeId) -> Vec<WindowId> {
        let tabs = self.root.find(id).map_or(&[][..], Node::tabs);
        let shown = tabs.iter().filter(|t| !t.hidden);
        shown.map(|t| t.window).collect()
    }

    /// What is really in view when `id` fills the screen. A space with one child that takes space
    /// looks the same as that child.
    pub fn sole(&self, id: NodeId) -> NodeId {
        match self.children(id)[..] {
            [only] => self.sole(only),
            _ => id,
        }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        let path = self.path(id);
        path.len().checked_sub(2).map(|i| path[i])
    }

    /// The nodes from the root down to `id`, both included. Empty when `id` is not here.
    pub fn path(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.root.path(id, &mut out);
        out
    }

    pub fn axis(&self, id: NodeId) -> Option<Axis> {
        match &self.root.find(id)?.kind {
            Kind::Split { axis, .. } => Some(*axis),
            _ => None,
        }
    }

    /// The children of a split that take up space. Empty for a leaf.
    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.children_that(id, Node::shows)
    }

    /// With those that take up no space, because their windows are minimised or not open yet.
    pub fn all_children(&self, id: NodeId) -> Vec<NodeId> {
        self.children_that(id, |_| true)
    }

    fn children_that(&self, id: NodeId, is_wanted: impl Fn(&Node) -> bool) -> Vec<NodeId> {
        match self.root.find(id).map(|n| &n.kind) {
            Some(Kind::Split { children, .. }) => {
                let nodes = children.iter().map(|c| &c.node);
                nodes.filter(|n| is_wanted(n)).map(|n| n.id).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Dock `window`, which is not docked yet, on one side of `target`, taking half its space. Next
    /// to a row or column that runs the same way, it joins that row or column.
    pub fn dock(&mut self, window: WindowId, target: NodeId, side: Side) {
        let node = self.leaf(window);
        let split = self.next;
        if self.root.insert_beside(target, side, node, split) {
            self.next += 1;
        }
    }

    /// Dock `window`, which is not docked yet, along a whole edge of `group`, inside a space of the
    /// two of them. Returns that space, so a camera on `group` can keep showing all of it.
    pub fn dock_beside_group(&mut self, window: WindowId, group: NodeId, side: Side) -> NodeId {
        let node = self.leaf(window);
        let split = self.next;
        self.next += 1;
        let Some(g) = self.root.find_mut(group) else {
            return group;
        };
        if let Kind::Split { axis, children } = &mut g.kind
            && *axis == side.axis()
        {
            let share = 1.0 / (children.len() + 1) as f64;
            children.iter_mut().for_each(|c| c.share *= 1.0 - share);
            let i = if side.is_after() { children.len() } else { 0 };
            children.insert(i, Child { share, node });
            return group;
        }
        let share = if matches!(g.kind, Kind::Split { .. }) {
            1.0 / 3.0
        } else {
            0.5
        };
        g.wrap(side, node, split, share);
        split
    }

    /// Add `window`, which is not docked yet, to the tabs of a leaf, and show it there.
    pub fn add_tab(&mut self, window: WindowId, target: NodeId) {
        if let Some(Kind::Stack { tabs, front }) = self.kind_mut(target) {
            *front = (*front + 1).min(tabs.len());
            let hidden = false;
            tabs.insert(*front, Tab { window, hidden });
        }
    }

    /// Show a window in front of the others it shares a place with.
    pub fn bring(&mut self, window: WindowId) {
        let leaf = self.node_of(window);
        if let Some(Kind::Stack { tabs, front }) = leaf.and_then(|id| self.kind_mut(id)) {
            *front = tabs.iter().position(|t| t.window == window).unwrap_or(0);
        }
    }

    /// Give a tab another place in its row. `to` counts the tabs that show.
    pub fn move_tab(&mut self, window: WindowId, to: usize) {
        let leaf = self.node_of(window);
        if let Some(Kind::Stack { tabs, front }) = leaf.and_then(|id| self.kind_mut(id))
            && let Some(from) = tabs.iter().position(|t| t.window == window)
        {
            let shown = tabs[*front].window;
            let tab = tabs.remove(from);
            let mut row = (0..tabs.len()).filter(|&i| !tabs[i].hidden);
            let at = row.nth(to).unwrap_or(tabs.len());
            tabs.insert(at, tab);
            *front = tabs.iter().position(|t| t.window == shown).unwrap_or(0);
        }
    }

    /// Put another window in the place of `old`.
    pub fn replace(&mut self, old: WindowId, new: Tab) {
        if let Some(tab) = self.tab_mut(old) {
            *tab = new;
        }
    }

    fn kind_mut(&mut self, id: NodeId) -> Option<&mut Kind> {
        self.root.find_mut(id).map(|n| &mut n.kind)
    }

    fn tab_mut(&mut self, window: WindowId) -> Option<&mut Tab> {
        let leaf = self.node_of(window)?;
        match self.kind_mut(leaf)? {
            Kind::Stack { tabs, .. } => tabs.iter_mut().find(|t| t.window == window),
            _ => None,
        }
    }

    /// Remove a window. Its neighbours take the space. Returns whether it was docked.
    pub fn undock(&mut self, window: WindowId) -> bool {
        self.root.remove(window)
    }

    /// A hidden window keeps its place in the tree and takes no space. One that comes back shows
    /// in front of its tabs.
    pub fn set_hidden(&mut self, window: WindowId, hide: bool) {
        if let Some(tab) = self.tab_mut(window) {
            tab.hidden = hide;
        }
        if !hide {
            self.bring(window);
        }
    }

    pub fn shape(&self) -> Shape {
        self.root.shape()
    }

    /// Nodes get their number in reading order, a space before what is in it. None when the shape
    /// can't be a layout.
    pub fn from_shape(shape: Shape) -> Option<Self> {
        let mut made = Layout {
            desktop: NodeId::MAX,
            next: 0,
            ..Layout::new()
        };
        made.root = made.build(shape)?;
        let mut windows = made.windows();
        let count = windows.len();
        windows.sort();
        windows.dedup();
        (made.desktop != NodeId::MAX && windows.len() == count).then_some(made)
    }

    fn build(&mut self, shape: Shape) -> Option<Node> {
        let id = self.next;
        self.next += 1;
        let kind = match shape {
            Shape::Desktop if self.desktop == NodeId::MAX => {
                self.desktop = id;
                Kind::Desktop
            }
            Shape::Desktop => return None,
            Shape::Stack { tabs, front } if front < tabs.len() => Kind::Stack { tabs, front },
            Shape::Stack { .. } => return None,
            Shape::Split { axis, children } => {
                let total: f64 = children.iter().map(|(share, _)| share).sum();
                // Below that, a place has no width that a screen can show.
                let good = |share: f64| share / total > 1e-6;
                if children.len() < 2
                    || !total.is_finite()
                    || !children
                        .iter()
                        .all(|(share, _)| *share > 0.0 && good(*share))
                {
                    return None;
                }
                let mut made = Vec::new();
                for (share, shape) in children {
                    let (share, node) = (share / total, self.build(shape)?);
                    made.push(Child { share, node });
                }
                let children = made;
                Kind::Split { axis, children }
            }
        };
        Some(Node { id, kind })
    }

    /// The number `from_shape` gives a node, once this layout is saved and built again.
    pub fn index_of(&self, id: NodeId) -> Option<NodeId> {
        let mut all = Vec::new();
        self.root.each(&mut |n| all.push(n.id));
        all.iter().position(|&n| n == id).map(|i| i as NodeId)
    }

    /// Move the gap after child `index` by a part of the split's length.
    pub fn move_gap(&mut self, split: NodeId, index: usize, by: f64) {
        let Some(Node {
            kind: Kind::Split { children, .. },
            ..
        }) = self.root.find_mut(split)
        else {
            return;
        };
        let shown: f64 = children
            .iter()
            .filter(|c| c.node.shows())
            .map(|c| c.share)
            .sum();
        let Some(next) = (index + 1..children.len()).find(|&i| children[i].node.shows()) else {
            return;
        };
        let min = MIN_SHARE * shown;
        let (a, b) = (children[index].share, children[next].share);
        // A side that is already under the limit may grow, and may not shrink.
        let by = (by * shown).clamp(-(a - min).max(0.0), (b - min).max(0.0));
        children[index].share = a + by;
        children[next].share = b - by;
    }

    /// Where a node goes when the whole tree fills `area`. None when it takes no space.
    pub fn rect_of(&self, id: NodeId, area: Rect) -> Option<Rect> {
        let mut out = None;
        self.walk(area, &mut |n, r| {
            if n.id == id {
                out = Some(r);
            }
        });
        out
    }

    /// Every leaf that takes space, with its place when the whole tree fills `area`.
    pub fn leaves(&self, area: Rect) -> Vec<(NodeId, Rect)> {
        let mut out = Vec::new();
        self.walk(area, &mut |n, r| {
            if !matches!(n.kind, Kind::Split { .. }) {
                out.push((n.id, r));
            }
        });
        out
    }

    pub fn gaps(&self, area: Rect) -> Vec<Gap> {
        let mut out = Vec::new();
        self.walk(area, &mut |n, r| {
            let Kind::Split { axis, .. } = &n.kind else {
                return;
            };
            let placed: Vec<_> = n.placed(r).collect();
            for pair in placed.windows(2) {
                let next = pair[1].2;
                let (line, span) = match axis {
                    Axis::Row => (Rect { w: 0.0, ..next }, r.w),
                    Axis::Column => (Rect { h: 0.0, ..next }, r.h),
                };
                out.push(Gap {
                    split: n.id,
                    index: pair[0].0,
                    axis: *axis,
                    line,
                    span,
                });
            }
        });
        out
    }

    fn walk(&self, area: Rect, f: &mut impl FnMut(&Node, Rect)) {
        if self.root.shows() {
            self.root.walk(area, f);
        }
    }

    fn leaf(&mut self, window: WindowId) -> Node {
        let id = self.next;
        self.next += 1;
        Node {
            id,
            kind: Kind::Stack {
                tabs: vec![Tab {
                    window,
                    hidden: false,
                }],
                front: 0,
            },
        }
    }
}

impl Node {
    fn tabs(&self) -> &[Tab] {
        match &self.kind {
            Kind::Stack { tabs, .. } => tabs,
            _ => &[],
        }
    }

    /// The window that shows here, or would if it was not hidden.
    fn window(&self) -> Option<WindowId> {
        let Kind::Stack { tabs, front } = &self.kind else {
            return None;
        };
        let (before, after) = tabs.split_at(*front);
        let nearest = after.iter().chain(before.iter().rev());
        let shown = nearest.clone().find(|t| !t.hidden);
        shown.or(nearest.clone().next()).map(|t| t.window)
    }

    fn each(&self, f: &mut impl FnMut(&Node)) {
        f(self);
        if let Kind::Split { children, .. } = &self.kind {
            children.iter().for_each(|c| c.node.each(f));
        }
    }

    fn shape(&self) -> Shape {
        match &self.kind {
            Kind::Desktop => Shape::Desktop,
            Kind::Stack { tabs, front } => Shape::Stack {
                tabs: tabs.clone(),
                front: *front,
            },
            Kind::Split { axis, children } => Shape::Split {
                axis: *axis,
                children: children.iter().map(|c| (c.share, c.node.shape())).collect(),
            },
        }
    }

    fn shows(&self) -> bool {
        match &self.kind {
            Kind::Desktop => true,
            Kind::Stack { tabs, .. } => tabs.iter().any(|t| !t.hidden),
            Kind::Split { children, .. } => children.iter().any(|c| c.node.shows()),
        }
    }

    fn find(&self, id: NodeId) -> Option<&Node> {
        if self.id == id {
            return Some(self);
        }
        match &self.kind {
            Kind::Split { children, .. } => children.iter().find_map(|c| c.node.find(id)),
            _ => None,
        }
    }

    fn find_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        if self.id == id {
            return Some(self);
        }
        match &mut self.kind {
            Kind::Split { children, .. } => children.iter_mut().find_map(|c| c.node.find_mut(id)),
            _ => None,
        }
    }

    fn path(&self, id: NodeId, out: &mut Vec<NodeId>) -> bool {
        out.push(self.id);
        if self.id == id {
            return true;
        }
        if let Kind::Split { children, .. } = &self.kind
            && children.iter().any(|c| c.node.path(id, out))
        {
            return true;
        }
        out.pop();
        false
    }

    fn each_leaf(&self, f: &mut impl FnMut(&Node)) {
        match &self.kind {
            Kind::Split { children, .. } => children.iter().for_each(|c| c.node.each_leaf(f)),
            _ => f(self),
        }
    }

    /// The children that take space: index, node and place.
    fn placed(&self, r: Rect) -> impl Iterator<Item = (usize, &Node, Rect)> {
        let (axis, children) = match &self.kind {
            Kind::Split { axis, children } => (*axis, children.as_slice()),
            _ => (Axis::Row, [].as_slice()),
        };
        let shown = move || children.iter().enumerate().filter(|(_, c)| c.node.shows());
        let total: f64 = shown().map(|(_, c)| c.share).sum();
        let mut before = 0.0;
        shown().map(move |(i, c)| {
            let (from, part) = (before / total, c.share / total);
            before += c.share;
            let place = match axis {
                Axis::Row => Rect {
                    x: r.x + r.w * from,
                    w: r.w * part,
                    ..r
                },
                Axis::Column => Rect {
                    y: r.y + r.h * from,
                    h: r.h * part,
                    ..r
                },
            };
            (i, &c.node, place)
        })
    }

    fn walk(&self, r: Rect, f: &mut impl FnMut(&Node, Rect)) {
        f(self, r);
        for (_, node, place) in self.placed(r) {
            node.walk(place, f);
        }
    }

    /// Put `new` and this node in a split that takes this node's place.
    fn wrap(&mut self, side: Side, new: Node, split: NodeId, share: f64) {
        let kind = Kind::Split {
            axis: side.axis(),
            children: Vec::new(),
        };
        let old = std::mem::replace(self, Node { id: split, kind });
        let Kind::Split { children, .. } = &mut self.kind else {
            unreachable!()
        };
        children.push(Child {
            share: 1.0 - share,
            node: old,
        });
        children.insert(side.is_after() as usize, Child { share, node: new });
    }

    fn insert_beside(&mut self, target: NodeId, side: Side, new: Node, split: NodeId) -> bool {
        if self.id == target {
            self.wrap(side, new, split, 0.5);
            return true;
        }
        let Kind::Split { axis, children } = &mut self.kind else {
            return false;
        };
        let Some(i) = children.iter().position(|c| c.node.find(target).is_some()) else {
            return false;
        };
        if children[i].node.id == target && *axis == side.axis() {
            children[i].share /= 2.0;
            let share = children[i].share;
            children.insert(i + side.is_after() as usize, Child { share, node: new });
            return true;
        }
        children[i].node.insert_beside(target, side, new, split)
    }

    fn remove(&mut self, window: WindowId) -> bool {
        if let Kind::Stack { tabs, front } = &mut self.kind {
            let Some(i) = tabs.iter().position(|t| t.window == window) else {
                return false;
            };
            // The next tab moves up to the front. After the last one, it is the one before.
            tabs.remove(i);
            if i < *front || *front == tabs.len() {
                *front = front.saturating_sub(1);
            }
            return true;
        }
        let Kind::Split { children, .. } = &mut self.kind else {
            return false;
        };
        let is_only = |n: &Node| matches!(n.tabs(), [t] if t.window == window);
        if let Some(i) = children.iter().position(|c| is_only(&c.node)) {
            let gone = children.remove(i).share;
            // The neighbours on each side take it. Shares only matter relative to each other, so
            // the windows further away keep their size when the total stays the same.
            let sides: Vec<usize> = [i.checked_sub(1), Some(i)]
                .into_iter()
                .flatten()
                .filter(|&n| n < children.len())
                .collect();
            let beside: f64 = sides.iter().map(|&n| children[n].share).sum();
            for n in sides {
                children[n].share += gone * children[n].share / beside;
            }
        } else if !children.iter_mut().any(|c| c.node.remove(window)) {
            return false;
        }
        if children.len() == 1 {
            *self = children.pop().expect("one child").node;
        }
        true
    }
}
