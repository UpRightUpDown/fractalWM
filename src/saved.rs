//! Layouts as text, so that they come back after fractalWM or the PC restarts, and the rules for
//! which open window is which saved one.
//!
//! Other programs of the user can change the file, so nothing in it is trusted. A board that makes
//! no sense is left out, and the rest is still used.

use std::collections::HashMap;
use std::str::{FromStr, Lines, Split};
use std::sync::atomic::{AtomicIsize, Ordering};

use crate::camera::View;
use crate::layout::{Axis, Layout, NodeId, Shape, Tab, WindowId};

const FIRST_LINE: &str = "fractalWM layouts 1";
const MAX_BYTES: usize = 1 << 20;
const MAX_BOARDS: usize = 200;
const MAX_DEPTH: usize = 256;
/// In one stack or split.
const MAX_CHILDREN: usize = 200;
const MAX_VIEWS: usize = 100;
/// The longest name of a view, in characters.
pub const MAX_NAME: usize = 60;
/// Saved windows get numbers from here down, which Windows never uses. No two get the same.
static NEXT_WAITING: AtomicIsize = AtomicIsize::new(-(1 << 40));

/// What a window looks like from the outside.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct App {
    /// The path of its program.
    pub program: String,
    pub class: String,
    pub title: String,
}

/// All that is known about a window, to find it again.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Known {
    pub window: WindowId,
    pub process: u32,
    /// When its process started, because Windows uses process numbers again.
    pub started: u64,
    /// The last day it was open, counted from 1970.
    pub day: u32,
    pub app: App,
}

/// The layout of one monitor on one virtual desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// The virtual desktop, as Windows numbers them. Empty when Windows did not say.
    pub desktop: String,
    pub monitor: String,
    pub layout: Layout,
    /// What the camera shows.
    pub at: NodeId,
    pub views: Vec<View>,
    /// The windows in the layout. In a layout that was read, the numbers only stand for a window
    /// that is still to be found.
    pub windows: HashMap<WindowId, Known>,
}

impl Board {
    /// The same layout, in which every window is still to be found.
    pub fn to_find(self) -> Option<Self> {
        read(&write(&[self])).pop()
    }
}

pub fn write(boards: &[Board]) -> String {
    let mut out = format!("{FIRST_LINE}\n");
    for b in boards {
        let at = b.layout.index_of(b.at).unwrap_or(0);
        line(
            &mut out,
            &["board", &b.desktop, &b.monitor, &at.to_string()],
        );
        write_shape(&mut out, 1.0, &b.layout.shape(), &b.windows);
        for v in &b.views {
            if let Some(node) = b.layout.index_of(v.node) {
                line(&mut out, &["view", &node.to_string(), &v.name]);
            }
        }
    }
    out
}

fn write_shape(out: &mut String, share: f64, shape: &Shape, windows: &HashMap<WindowId, Known>) {
    let share = share.to_string();
    match shape {
        Shape::Desktop => line(out, &["desktop", &share]),
        Shape::Stack { tabs, front } => {
            let (count, front) = (tabs.len().to_string(), front.to_string());
            line(out, &["stack", &share, &count, &front]);
            for tab in tabs {
                let none = Known::default();
                let k = windows.get(&tab.window).unwrap_or(&none);
                let hidden = if tab.hidden { "hidden" } else { "shown" };
                let numbers = [k.window as u64, k.process as u64, k.started, k.day as u64];
                let [window, process, started, day] = numbers.map(|n| n.to_string());
                let App {
                    program,
                    class,
                    title,
                } = &k.app;
                let parts = [
                    "window", hidden, &window, &process, &started, &day, program, class, title,
                ];
                line(out, &parts);
            }
        }
        Shape::Split { axis, children } => {
            let axis = match axis {
                Axis::Row => "row",
                Axis::Column => "column",
            };
            line(out, &[axis, &share, &children.len().to_string()]);
            for (share, child) in children {
                write_shape(out, *share, child, windows);
            }
        }
    }
}

/// One line with tabs between the parts. A part can hold anything, a window title for one.
fn line(out: &mut String, parts: &[&str]) {
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push('\t');
        }
        for c in part.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\t' => out.push_str("\\t"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                c => out.push(c),
            }
        }
    }
    out.push('\n');
}

fn plain(part: &str) -> String {
    let mut out = String::new();
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

pub fn read(text: &str) -> Vec<Board> {
    let mut out: Vec<Board> = Vec::new();
    let mut lines = text.lines();
    if text.len() > MAX_BYTES || lines.next() != Some(FIRST_LINE) {
        return out;
    }
    // After a board that makes no sense, look for where the next one starts.
    while let Some(start) = lines.find(|l| l.starts_with("board\t")) {
        if out.len() == MAX_BOARDS {
            break;
        }
        let mut ahead = lines.clone();
        let mut reader = Reader {
            lines: &mut ahead,
            windows: HashMap::new(),
        };
        if let Some(board) = reader.board(start) {
            let is_same = |b: &Board| (&b.desktop, &b.monitor) == (&board.desktop, &board.monitor);
            if !out.iter().any(is_same) {
                out.push(board);
            }
        }
    }
    out
}

struct Reader<'a, 'b> {
    lines: &'a mut Lines<'b>,
    windows: HashMap<WindowId, Known>,
}

impl Reader<'_, '_> {
    fn board(&mut self, start: &str) -> Option<Board> {
        let mut parts = start.split('\t');
        parts.next();
        let (desktop, monitor) = (plain(parts.next()?), plain(parts.next()?));
        let at = number(&mut parts)?;
        let (_, shape) = self.shape(0)?;
        let layout = Layout::from_shape(shape)?;
        let views = self.views(&layout);
        Some(Board {
            desktop,
            monitor,
            at: if layout.has(at) { at } else { layout.root() },
            layout,
            views,
            windows: std::mem::take(&mut self.windows),
        })
    }

    fn views(&mut self, layout: &Layout) -> Vec<View> {
        let mut out: Vec<View> = Vec::new();
        while let Some(line) = self
            .lines
            .clone()
            .next()
            .filter(|l| l.starts_with("view\t"))
        {
            self.lines.next();
            let mut parts = line.split('\t');
            parts.next();
            let node = number(&mut parts).filter(|&id| layout.has(id));
            let name = parts.next().and_then(|name| view_name(&plain(name)));
            if let (Some(node), Some(name)) = (node, name)
                && out.len() < MAX_VIEWS
                && !out.iter().any(|v| v.name == name)
            {
                out.push(View { name, node });
            }
        }
        out
    }

    fn shape(&mut self, depth: usize) -> Option<(f64, Shape)> {
        let mut parts = self.lines.next()?.split('\t');
        let kind = parts.next()?;
        let share: f64 = number(&mut parts)?;
        let shape = match kind {
            "desktop" => Shape::Desktop,
            "stack" => {
                let count: usize = number(&mut parts)?;
                let front = number(&mut parts)?;
                let count = Some(count).filter(|&n| n <= MAX_CHILDREN)?;
                let tabs = (0..count).map(|_| self.tab()).collect::<Option<_>>()?;
                Shape::Stack { tabs, front }
            }
            "row" | "column" if depth < MAX_DEPTH => {
                let count: usize = number(&mut parts)?;
                let count = Some(count).filter(|&n| n <= MAX_CHILDREN)?;
                let children = (0..count).map(|_| self.shape(depth + 1));
                Shape::Split {
                    axis: if kind == "row" {
                        Axis::Row
                    } else {
                        Axis::Column
                    },
                    children: children.collect::<Option<_>>()?,
                }
            }
            _ => return None,
        };
        Some((share, shape))
    }

    fn tab(&mut self) -> Option<Tab> {
        let mut parts = self.lines.next()?.split('\t');
        if parts.next()? != "window" {
            return None;
        }
        // Whether it was minimised does not matter. The window itself will tell.
        parts.next()?;
        let known = Known {
            window: number::<u64>(&mut parts)? as WindowId,
            process: number(&mut parts)?,
            started: number(&mut parts)?,
            day: number(&mut parts)?,
            app: App {
                program: plain(parts.next()?),
                class: plain(parts.next()?),
                title: plain(parts.next()?),
            },
        };
        let window = waiting_id();
        self.windows.insert(window, known);
        Some(Tab {
            window,
            hidden: true,
        })
    }
}

/// What stands in a layout for a window that is not there.
pub fn waiting_id() -> WindowId {
    NEXT_WAITING.fetch_sub(1, Ordering::Relaxed)
}

/// A name as the menu can show it. None when nothing is left of it.
pub fn view_name(text: &str) -> Option<String> {
    let clean = text.replace(char::is_control, " ");
    let name: String = clean.trim().chars().take(MAX_NAME).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

fn number<T: FromStr>(parts: &mut Split<char>) -> Option<T> {
    parts.next()?.parse().ok()
}

/// The saved windows that never closed, with their number then and now.
pub fn same(waiting: &HashMap<WindowId, Known>, open: &[Known]) -> Vec<(WindowId, WindowId)> {
    let is_same = |a: &Known, b: &Known| {
        (a.window, a.process, a.started) == (b.window, b.process, b.started)
            && a.app.program == b.app.program
    };
    let find = |k: &Known| open.iter().find(|o| is_same(k, o));
    let found = waiting.iter().filter_map(|(&id, k)| Some((id, find(k)?)));
    found.map(|(id, o)| (id, o.window)).collect()
}

/// Which open window is which saved one. Only when there is no doubt: it is the same window, or
/// its program, class and title all match and nothing else on either side does.
pub fn pair(waiting: &HashMap<WindowId, Known>, open: &[Known]) -> Vec<(WindowId, WindowId)> {
    let mut out = same(waiting, open);
    let looks = |k: &Known| {
        let title = lasting(&k.app.title).to_string();
        (k.app.program.clone(), k.app.class.clone(), title)
    };
    let waits: Vec<_> = waiting
        .iter()
        .filter(|(id, _)| !out.iter().any(|(w, _)| w == *id))
        .map(|(&id, k)| (id, looks(k)))
        .collect();
    let opens: Vec<_> = open
        .iter()
        .filter(|o| !out.iter().any(|(_, w)| *w == o.window))
        .map(|o| (o.window, looks(o)))
        .collect();
    for (id, look) in &waits {
        let waits_alike = waits.iter().filter(|(_, l)| l == look).count();
        let mut alike = opens.iter().filter(|(_, l)| l == look);
        if let (1, Some(&(w, _)), None) = (waits_alike, alike.next(), alike.next())
            && !look.0.is_empty()
            && !look.2.is_empty()
        {
            out.push((*id, w));
        }
    }
    out
}

/// Which open window gets which place that is left, when an app may have opened its windows again
/// with other titles. It has to be the same program and the same kind of window. The ones whose
/// titles have most in common go first. With nothing to tell them apart, they go in order.
pub fn alike(waiting: &[(WindowId, Known)], open: &[Known]) -> Vec<(WindowId, WindowId)> {
    /// It shows the windows of every Store app, so its name says nothing.
    const STORE: &str = "applicationframehost.exe";
    // An update can move a program to another folder.
    let name = |k: &Known| {
        let name = k.app.program.rsplit('\\').next().unwrap_or_default();
        name.to_lowercase()
    };
    let mut pairs = Vec::new();
    for (i, (_, a)) in waiting.iter().enumerate() {
        for (j, b) in open.iter().enumerate() {
            let program = name(a);
            let score = in_common(lasting(&a.app.title), lasting(&b.app.title));
            if !program.is_empty()
                && program == name(b)
                && a.app.class == b.app.class
                && (score > 0.0 || program != STORE)
            {
                pairs.push((score, i, j));
            }
        }
    }
    // Sorting keeps the order of those that are equal.
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (_, i, j) in pairs {
        if !out.iter().any(|&(a, b)| a == i || b == j) {
            out.push((i, j));
        }
    }
    let found = out.into_iter();
    found.map(|(i, j)| (waiting[i].0, open[j].window)).collect()
}

/// The part of the words of two titles that they share, from 0 to 1.
fn in_common(a: &str, b: &str) -> f64 {
    let words = |title: &str| -> Vec<String> {
        let title = title.to_lowercase();
        let words = title.split(|c: char| !c.is_alphanumeric());
        words.filter(|w| !w.is_empty()).map(String::from).collect()
    };
    let (a, mut b) = (words(a), words(b));
    let total = a.len() + b.len();
    let shared = a.iter().filter(|w| {
        let at = b.iter().position(|v| v == *w);
        at.map(|i| b.swap_remove(i)).is_some()
    });
    match shared.count() {
        0 => 0.0,
        n => 2.0 * n as f64 / total as f64,
    }
}

/// The part of a title that stays when a document has unsaved changes or a message comes in, such
/// as "Notes" in "*Notes" and "Inbox" in "(3) Inbox".
fn lasting(title: &str) -> &str {
    let title = title.trim_start_matches(['*', '\u{25cf}', ' ']);
    let count = title.strip_prefix('(').and_then(|t| t.split_once(") "));
    match count {
        Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '+') => {
            rest
        }
        _ => title,
    }
    .trim()
}
