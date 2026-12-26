//! Which node fills the screen, and how to move between nodes.

use crate::layout::{Layout, NodeId, Rect, Side};

const UNIT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

#[derive(Clone, Debug)]
pub struct Camera {
    at: NodeId,
    back: Vec<NodeId>,
    forward: Vec<NodeId>,
    /// Places the user gave a name, in the order they were made.
    pub views: Vec<View>,
}

/// A window, or a space of several, with a name to go back to it.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub name: String,
    pub node: NodeId,
}

impl Camera {
    pub fn new(layout: &Layout) -> Self {
        Camera {
            at: layout.root(),
            back: Vec::new(),
            forward: Vec::new(),
            views: Vec::new(),
        }
    }

    /// The node that fills the screen.
    pub fn at(&self) -> NodeId {
        self.at
    }

    pub fn go(&mut self, to: NodeId) {
        if to != self.at {
            self.back.push(self.at);
            self.forward.clear();
            self.at = to;
        }
    }

    /// Show a larger space that holds what is in view. This is not a step to go back from.
    pub fn widen(&mut self, to: NodeId) {
        self.at = to;
    }

    /// Go to `target`, or back to where you were if you are already there.
    pub fn toggle(&mut self, target: NodeId, layout: &Layout) {
        if layout.sole(self.at) == layout.sole(target) {
            self.back(layout);
        } else {
            self.go(target);
        }
    }

    /// Go from a window on its own back to the last wider view it was seen in, or else to the space
    /// around it.
    pub fn leave(&mut self, layout: &Layout) {
        let path = layout.path(self.at);
        let is_wider = |id: &NodeId| path.contains(id) && looks_different(layout, *id, self.at);
        match self.back.iter().rposition(is_wider) {
            Some(i) if i + 1 == self.back.len() => self.back(layout),
            Some(i) => self.go(self.back[i]),
            None => self.step_out(layout),
        }
    }

    /// Give a place a name. A name that is taken moves there.
    pub fn save_view(&mut self, name: &str, node: NodeId) {
        match self.views.iter_mut().find(|v| v.name == name) {
            Some(view) => view.node = node,
            None => self.views.push(View {
                name: name.into(),
                node,
            }),
        }
    }

    pub fn back(&mut self, layout: &Layout) {
        Self::through(&mut self.back, &mut self.forward, &mut self.at, layout);
    }

    pub fn forward(&mut self, layout: &Layout) {
        Self::through(&mut self.forward, &mut self.back, &mut self.at, layout);
    }

    fn through(from: &mut Vec<NodeId>, to: &mut Vec<NodeId>, at: &mut NodeId, layout: &Layout) {
        while let Some(id) = from.pop() {
            if id != *at && shows(layout, id) {
                to.push(*at);
                *at = id;
                return;
            }
        }
    }

    pub fn step_out(&mut self, layout: &Layout) {
        let around = layout.path(self.at).into_iter().rev();
        if let Some(wider) = around
            .skip(1)
            .find(|&id| looks_different(layout, id, self.at))
        {
            self.go(wider);
        }
    }

    /// Go one level down, towards `leaf`.
    pub fn step_in(&mut self, layout: &Layout, leaf: NodeId) {
        let path = layout.path(leaf);
        let below = path.into_iter().skip_while(|&id| id != self.at);
        if let Some(next) = below
            .skip(1)
            .find(|&id| looks_different(layout, id, self.at))
        {
            self.go(next);
        }
    }

    /// Go to the neighbour on one side. From a leaf that is the nearest leaf there, and from a
    /// space it is the space beside it.
    pub fn sideways(&mut self, layout: &Layout, side: Side) {
        let path = layout.path(self.at);
        for pair in path.windows(2).rev() {
            let (parent, child) = (pair[0], pair[1]);
            if layout.axis(parent) != Some(side.axis()) {
                continue;
            }
            let siblings = layout.children(parent);
            let i = siblings.iter().position(|&id| id == child);
            let next = i.and_then(|i| {
                if side.is_after() {
                    i.checked_add(1)
                } else {
                    i.checked_sub(1)
                }
            });
            if let Some(&next) = next.and_then(|i| siblings.get(i)) {
                let is_leaf = layout.axis(self.at).is_none();
                self.go(if is_leaf {
                    self.nearest_leaf(layout, next)
                } else {
                    next
                });
                return;
            }
        }
    }

    fn nearest_leaf(&self, layout: &Layout, within: NodeId) -> NodeId {
        let leaves = layout.leaves(UNIT);
        let Some((_, from)) = leaves.iter().find(|(id, _)| *id == self.at) else {
            return within;
        };
        let (x, y) = from.center();
        let distance = |r: &Rect| (r.center().0 - x).hypot(r.center().1 - y);
        leaves
            .iter()
            .filter(|(id, _)| layout.path(*id).contains(&within))
            .min_by(|a, b| distance(&a.1).total_cmp(&distance(&b.1)))
            .map_or(within, |(id, _)| *id)
    }

    /// Keep showing the same thing after the layout changed from `before` to `after`.
    pub fn follow(&mut self, before: &Layout, after: &Layout) {
        self.views.retain_mut(|v| {
            let left = left_of(before, after, v.node);
            v.node = left.unwrap_or(v.node);
            left.is_some()
        });
        // The root gets a new id when the tree grows or shrinks at the top. It is still everything.
        for id in self
            .back
            .iter_mut()
            .chain(&mut self.forward)
            .chain([&mut self.at])
        {
            if *id == before.root() {
                *id = after.root();
            }
        }
        if shows(after, self.at) {
            return;
        }
        // A space with one child left dissolves into that child.
        let left = before
            .children(self.at)
            .into_iter()
            .find(|&id| shows(after, id));
        let around = || {
            before
                .path(self.at)
                .into_iter()
                .rev()
                .find(|&id| shows(after, id))
        };
        self.at = left.or_else(around).unwrap_or(after.root());
    }
}

/// What is left of a node after the layout changed. A space with one child left dissolves into that
/// child, also when it is minimised or not open yet.
pub fn left_of(before: &Layout, after: &Layout, node: NodeId) -> Option<NodeId> {
    if node == before.root() {
        return Some(after.root());
    }
    if after.has(node) {
        return Some(node);
    }
    let children = before.all_children(node);
    children.into_iter().find(|&id| after.has(id))
}

/// Levels in which everything else is minimised look the same, so nobody should step through them.
fn looks_different(layout: &Layout, a: NodeId, b: NodeId) -> bool {
    layout.sole(a) != layout.sole(b)
}

fn shows(layout: &Layout, id: NodeId) -> bool {
    layout.rect_of(id, UNIT).is_some()
}
