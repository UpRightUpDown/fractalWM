//! One monitor: keeps the real windows on it, its backdrop and its layout in step.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fractalwm::camera::{Camera, left_of};
use fractalwm::layout::{Axis, Gap, Layout, NodeId, Rect, Tab, WindowId};
use fractalwm::saved::{self, Board, Known};
use fractalwm::scene::{
    Drop, Fit, GAP, Scene, behind_picture, close_button, drop_window, fit, float_home, float_place,
    keep_views, on_screen,
};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::events::Command;
use crate::rescue::{self, Place, Places};
use crate::stage::{Icon, Mark, Stage, set_pointer};
use crate::tray::Tray;
use crate::win::{self, Monitor};

/// Below this a window is hard to work in, so it becomes a picture even if the app allows less.
/// Three columns on a laptop screen, 1280 wide after scaling, still fit.
const USABLE: (f64, f64) = (400.0, 240.0);
const MOTION: Duration = Duration::from_millis(240);
/// How long a dragged window stays over a new spot before the others make room.
const DWELL: Duration = Duration::from_millis(90);
/// How long Windows may take to give a window its size back after Esc.
const UNSURE: Duration = Duration::from_millis(200);
/// Closing a window makes Windows activate another one. Within this time that is not the user.
const AFTER_CLOSE: Duration = Duration::from_millis(400);

/// How far from its row a tab goes before its window comes out.
const TEAR: f64 = 24.0;
/// How long the pointer stays on something before its name shows.
const HOVER: Duration = Duration::from_millis(500);

/// How long after a layout came back a window with another title can still get a place in it. The
/// PC may be starting, and then the apps open one after another.
const RETURNING: Duration = Duration::from_secs(600);

/// How many days a saved layout keeps the place of a window that does not come back.
const KEEP: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// The window itself, above the backdrop.
    Real,
    Picture,
    Icon,
    /// Out of view, below the backdrop.
    Covered,
    /// Out of view past the edge of the screen, because there is no backdrop to cover it.
    Away,
}

pub struct Window {
    /// Where it floats when the Desktop fills the screen.
    pub home: Rect,
    /// Where it goes when fractalWM lets go of it.
    place: Place,
    /// It is not where the user left it, so `home` and `place` say where that was. The user can
    /// move the others at any time, so for those both are read again before they are used.
    pub ours: bool,
    /// Its place while it is maximised, noted when Windows told. Windows makes such a window small
    /// as soon as the user drags it, so once we hear of the drag it can be too late to ask.
    full: Option<Place>,
    /// What that was, and the tick at which it was seen to be over.
    lost: Option<(u32, Place)>,
    /// It is docked and has the screen to itself, so it should be maximised.
    fills: bool,
    /// We told it to be maximised, or not to be any more, and it is not that far yet.
    told: bool,
    /// Its app lets it be maximised.
    can_fill: bool,
    /// Until then, Windows may still be giving it the size back that it had before Esc.
    unsure: Option<Instant>,
    /// It floats over a view without the Desktop, because the user opened or put it there. It
    /// stays until the camera moves.
    over: bool,
    min: (f64, f64),
    resizable: bool,
    pub how: How,
    /// Where it is drawn right now, as itself or as a picture.
    now: Rect,
    icon: Option<Icon>,
    /// For its tab.
    small: Option<Icon>,
    /// The place it was last given.
    asked: Rect,
    /// How often in a row it did not take that place.
    refused: u8,
    pub known: Known,
    /// When it was first seen. None once the user has moved it.
    pub fresh: Option<Instant>,
    /// It has the place of this saved window, only because it looks like it.
    stands_for: Option<Known>,
}

struct Target {
    window: WindowId,
    to: Rect,
    how: How,
    /// It is maximised.
    full: bool,
    /// Where the real window goes, and whether to resize it. None leaves it alone.
    real: Option<(Rect, bool)>,
    /// It is a tab behind another one.
    back: bool,
}

/// What the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// Of a window that is not in use, or its icon.
    Picture(WindowId),
    Tab(WindowId),
    /// The button that closes a tab.
    Close(WindowId),
}

struct Motion {
    start: Instant,
    /// Window, from, to.
    moves: Vec<(WindowId, Rect, Rect)>,
    is_done: bool,
}

pub struct Drag {
    pub window: WindowId,
    from: Rect,
    before: (Layout, Camera),
    /// The layout without the window, once it is clear that it is being moved.
    pub rest: Option<(Layout, Camera)>,
    was_maximised: bool,
    resizing: bool,
    spot: Option<Drop>,
    since: Instant,
    shown: Option<Drop>,
    /// When it is a picture that is dragged, where the pointer took hold of it.
    pub grip: Option<(f64, f64)>,
    pub came: Option<Came>,
}

/// Where a window was before it was dragged here from another monitor.
pub struct Came {
    /// The name of that monitor.
    pub monitor: String,
    pub before: (Layout, Camera),
    pub home: Rect,
}

/// What the monitors have in common.
pub struct Shared {
    pub tray: Tray,
    /// When a window last closed.
    closed: Cell<Option<Instant>>,
    /// When to save the layouts.
    pub save_at: Cell<Option<Instant>>,
    /// They changed, and nobody noted how they are now.
    pub is_changed: Cell<bool>,
    /// The window that is dragged, when it is not a picture.
    pub held: Cell<Option<WindowId>>,
    /// How it was before fractalWM started.
    pub snapping: Cell<win::Snapping>,
    /// The places of the windows on each monitor, and what the file has now.
    places: RefCell<HashMap<String, Places>>,
    saved: RefCell<Option<Places>>,
    told_unsaved: Cell<bool>,
}

impl Shared {
    pub fn new(tray: Tray, snapping: win::Snapping) -> Self {
        Shared {
            tray,
            closed: Cell::new(None),
            save_at: Cell::new(None),
            is_changed: Cell::new(false),
            held: Cell::new(None),
            snapping: Cell::new(snapping),
            places: RefCell::default(),
            saved: RefCell::default(),
            told_unsaved: Cell::new(false),
        }
    }

    /// Where to put back the windows that fractalWM has moved.
    pub fn places(&self) -> Places {
        let mut all = rescue::left();
        all.extend(self.places.borrow().values().flatten());
        all
    }

    /// Note the places on one monitor, and save them all when that changes something.
    pub fn save_places(&self, monitor: &str, places: Places) {
        self.places.borrow_mut().insert(monitor.into(), places);
        let all = self.places();
        if self.saved.borrow().as_ref() == Some(&all) {
            return;
        }
        // Nothing may move before this is saved, so it is worth a short wait. Not each time, when
        // it never works.
        let tries = if self.told_unsaved.get() { 1 } else { 10 };
        if rescue::patiently(tries, || rescue::save(&all, self.snapping.get())).is_ok() {
            self.saved.replace(Some(all));
        } else {
            self.tell_unsaved();
        }
    }

    pub fn set_snapping(&self, to: win::Snapping) {
        self.snapping.set(to);
        let _ = rescue::patiently(10, || rescue::save(&self.places(), to));
    }

    pub fn tell_unsaved(&self) {
        if !self.told_unsaved.replace(true) {
            let text = "If fractalWM is killed, your windows stay where they are at that moment. \
                        Your layout may not come back next time.";
            self.tray.notice("fractalWM can't save its files", text);
        }
    }

    /// The title of a docked window changed. Some apps do that all the time.
    pub fn save_title(&self) {
        self.is_changed.set(true);
        let soon = Instant::now() + Duration::from_secs(10);
        let at = self.save_at.get().unwrap_or(soon);
        self.save_at.set(Some(at));
    }

    pub fn save_soon(&self) {
        self.is_changed.set(true);
        self.save_at
            .set(Some(Instant::now() + Duration::from_secs(1)));
    }
}

/// The layout and the windows of one virtual desktop on one monitor.
pub struct Desk {
    pub layout: Layout,
    pub camera: Camera,
    pub windows: HashMap<WindowId, Window>,
    /// Most recently used first.
    recent: Vec<WindowId>,
    /// Saved windows that have a hidden place in the layout, until they open again.
    pub waiting: HashMap<WindowId, Known>,
    /// When it was made, for a saved layout the time that it came back.
    pub since: Instant,
    /// What the camera showed when the layout was saved, until the windows there are back.
    resume: Option<NodeId>,
    /// The tabs of which the user maximised one, so that it covers the row of tabs, and what the
    /// camera showed before that.
    filled: Option<(NodeId, NodeId)>,
}

impl Desk {
    pub fn new() -> Self {
        let layout = Layout::new();
        Desk {
            camera: Camera::new(&layout),
            layout,
            windows: HashMap::new(),
            recent: Vec::new(),
            waiting: HashMap::new(),
            since: Instant::now(),
            resume: None,
            filled: None,
        }
    }

    /// A saved layout, in which every window is still to be found.
    pub fn from_board(mut b: Board) -> Self {
        let mut camera = Camera::new(&b.layout);
        camera.views = b.views;
        let mut resume = Some(b.at);
        let forgotten = b.windows.iter().filter(|(_, k)| is_forgotten(k));
        for w in forgotten.map(|(&w, _)| w).collect::<Vec<_>>() {
            let before = b.layout.clone();
            b.layout.undock(w);
            b.windows.remove(&w);
            camera.follow(&before, &b.layout);
            resume = resume.and_then(|at| left_of(&before, &b.layout, at));
        }
        Desk {
            resume: resume.filter(|&at| at != b.layout.desktop()),
            camera,
            layout: b.layout,
            waiting: b.windows,
            ..Desk::new()
        }
    }

    pub fn board(&self, desktop: &str, monitor: &str) -> Board {
        let windows = self.layout.windows().into_iter().filter_map(|w| {
            let open = self.windows.get(&w).map(|window| now_known(w, window));
            Some((w, open.or_else(|| self.waiting.get(&w).cloned())?))
        });
        Board {
            desktop: desktop.into(),
            monitor: monitor.into(),
            windows: windows.collect(),
            at: self.resume.unwrap_or(self.camera.at()),
            views: self.camera.views.clone(),
            layout: self.layout.clone(),
        }
    }

    /// Whether it came back so recently that its windows may still open one after another.
    pub fn is_returning(&self) -> bool {
        self.since.elapsed() < RETURNING
    }

    pub fn is_empty(&self) -> bool {
        self.layout.root() == self.layout.desktop()
    }

    pub fn undock(&mut self, w: WindowId) {
        let before = self.layout.clone();
        self.layout.undock(w);
        self.camera.follow(&before, &self.layout);
    }

    pub fn forget(&mut self, w: WindowId) -> Option<Window> {
        self.recent.retain(|&r| r != w);
        self.windows.remove(&w)
    }

    /// Give up a window that shows on another virtual desktop now. When it `comes_back`, its place
    /// waits for it.
    pub fn take_out(&mut self, w: WindowId, comes_back: bool) -> Option<Window> {
        let window = self.forget(w)?;
        if !comes_back {
            self.undock(w);
        } else if self.layout.node_of(w).is_some() {
            let (before, at) = (self.layout.clone(), self.camera.at());
            let id = saved::waiting_id();
            self.waiting.insert(id, now_known(w, &window));
            let place = Tab {
                window: id,
                hidden: true,
            };
            self.layout.replace(w, place);
            self.camera.follow(&before, &self.layout);
            if self.camera.at() != at {
                self.resume.get_or_insert(at);
            }
        }
        Some(window)
    }

    /// The window that a place waits for is somewhere else.
    pub fn give_up(&mut self, id: WindowId) {
        self.waiting.remove(&id);
        self.undock(id);
    }

    /// Show what was in view when the layout was left, unless the user went elsewhere since.
    fn go_on(&mut self) {
        let shows = |at: &mut NodeId| self.layout.shows(*at);
        if let Some(at) = self.resume.take_if(shows) {
            self.camera.widen(at);
        }
    }

    fn used(&mut self, w: WindowId) {
        self.recent.retain(|&r| r != w);
        self.recent.insert(0, w);
    }

    /// Bring the layout up to date after a time in which nobody told it about its windows.
    pub fn refresh(&mut self) {
        let before = self.layout.clone();
        for w in before.windows() {
            let leaf = before.node_of(w).expect("a window of this layout");
            let is_hidden = !before.tabs(leaf).contains(&w);
            if self.windows.contains_key(&w) {
                if win::is_minimised(w) != is_hidden {
                    self.layout.set_hidden(w, !is_hidden);
                }
            } else if !self.waiting.contains_key(&w) {
                self.layout.undock(w);
            }
        }
        self.camera.follow(&before, &self.layout);
    }

    fn places(&self) -> impl Iterator<Item = (WindowId, Place)> {
        let ours = self.windows.iter().filter(|(_, window)| window.ours);
        ours.map(|(&w, window)| (w, window.place))
    }
}

/// Whether a saved window has been away for so long that its place goes to the others.
pub fn is_forgotten(k: &Known) -> bool {
    k.day < win::today().saturating_sub(KEEP)
}

/// A tab on the way to another place in its row.
struct TabDrag {
    window: WindowId,
    /// How far from its left side the pointer took hold of it.
    grip: f64,
    before: Layout,
}

struct GapDrag {
    gap: Gap,
    from: (f64, f64),
    before: Layout,
}

pub struct Screen {
    /// Windows' name for the monitor, which stays the same after a restart.
    pub name: String,
    pub all: Rect,
    pub area: Rect,
    dpi: f64,
    pub stage: Stage,
    shared: Rc<Shared>,
    /// The virtual desktop that is in view, and the others the user has been to.
    pub desk: Desk,
    pub desks: HashMap<String, Desk>,
    motion: Option<Motion>,
    pub drag: Option<Drag>,
    gap_drag: Option<GapDrag>,
    tab_drag: Option<TabDrag>,
    hover: Option<Part>,
    /// When to show the name of what is under the pointer.
    name_at: Option<Instant>,
    /// The tab on which the middle button went down.
    middle: Option<WindowId>,
    /// What was under the pointer when the button went down, and where that was.
    pressed: Option<(Part, (f64, f64))>,
    /// The last time the button went down, that was on something.
    was_on_part: bool,
    /// The windows that are pictures or icons, from the bottom up.
    pile: Vec<WindowId>,
    refocus: bool,
    /// The user did something here, so the keyboard comes here from another monitor too.
    claim: bool,
    pub reveal: Option<(Instant, WindowId)>,
    /// When to draw the tabs again, after a title changed.
    redraw: Option<Instant>,
    check_sizes: Option<Instant>,
    /// When to see whether the user really took a window out of its maximised state.
    left: Option<(Instant, WindowId)>,
    /// When a window that the user maximised is done growing.
    grown: Option<Instant>,
    wheel: Option<Instant>,
}

impl Screen {
    pub fn new(monitor: Monitor, shared: Rc<Shared>) -> Self {
        let Monitor {
            name,
            all,
            area,
            dpi,
        } = monitor;
        Screen {
            name,
            all,
            area,
            dpi,
            stage: Stage::new(area),
            shared,
            desk: Desk::new(),
            desks: HashMap::new(),
            motion: None,
            drag: None,
            gap_drag: None,
            tab_drag: None,
            hover: None,
            name_at: None,
            middle: None,
            pressed: None,
            was_on_part: false,
            pile: Vec::new(),
            refocus: false,
            claim: false,
            reveal: None,
            redraw: None,
            check_sizes: None,
            left: None,
            grown: None,
            wheel: None,
        }
    }

    /// Whether anything is docked, so that the camera has somewhere to go.
    pub fn is_active(&self) -> bool {
        self.desk.layout.sole(self.desk.layout.root()) != self.desk.layout.desktop()
    }

    /// Whether the user holds a mouse button here.
    pub fn is_grabbed(&self) -> bool {
        let has_picture = self.drag.as_ref().is_some_and(|d| d.grip.is_some());
        let has_part = self.gap_drag.is_some() || self.tab_drag.is_some();
        self.pressed.is_some() || has_part || has_picture
    }

    /// Whether the layout is only a suggestion, in the middle of a drag.
    pub fn is_undecided(&self) -> bool {
        self.drag.is_some() || self.gap_drag.is_some() || self.tab_drag.is_some()
    }

    /// Leave this virtual desktop for another one, or end altogether. Windows stay where they are.
    pub fn leave(&mut self, next: Desk) -> Desk {
        self.motion = None;
        if let Some(g) = self.gap_drag.take() {
            self.desk.layout = g.before;
        }
        if let Some(t) = self.tab_drag.take() {
            self.desk.layout = t.before;
        }
        if let Some(d) = self.drag.take() {
            (self.desk.layout, self.desk.camera) = d.before;
        }
        (self.pressed, self.middle, self.reveal) = (None, None, None);
        self.grown = None;
        self.unhover();
        self.stage.hide();
        std::mem::replace(&mut self.desk, next)
    }

    /// Show the virtual desktop that the user came to.
    pub fn arrive(&mut self) {
        self.desk.refresh();
        self.desk.go_on();
        let now = top_owner(win::foreground());
        match self.desk.windows.get(&now) {
            // The user came for this one.
            Some(w) if w.how != How::Real => {
                self.reveal = Some((Instant::now() + Duration::from_millis(120), now));
            }
            _ => self.refocus = !self.is_bare(),
        }
        self.show(false);
    }

    // Time

    /// Do what is due, apart from motion. Returns when to do that next.
    pub fn tick(&mut self, is_dragging: bool) -> Option<Instant> {
        let now = Instant::now();
        let due = |at: &mut Instant| *at <= now;
        if !is_dragging && let Some((_, w)) = self.reveal.take_if(|(at, _)| due(at)) {
            self.reveal(w);
        }
        if self.motion.is_some() {
            return None;
        }
        if self.redraw.take_if(due).is_some() && self.stage.is_visible() {
            self.draw_marks(false);
        }
        if self.check_sizes.take_if(due).is_some() {
            self.look_at_sizes();
        }
        if self.name_at.take_if(due).is_some()
            && let Some(Part::Picture(w) | Part::Tab(w)) = self.hover
        {
            self.stage.show_name(Some(&win::title(w)), self.dpi);
        }
        if let Some((_, w)) = self.left.take_if(|(at, _)| due(at)) {
            self.leave_full(w);
        }
        if self.grown.take_if(due).is_some() {
            self.show(false);
        }
        let reveal = self.reveal.map(|(at, _)| at).filter(|_| !is_dragging);
        let left = self.left.map(|(at, _)| at);
        let others = [self.redraw, self.check_sizes, self.name_at, self.grown];
        others.into_iter().chain([reveal, left]).flatten().min()
    }

    // Commands

    pub fn float_all(&mut self) {
        self.desk.waiting.clear();
        self.change(|l| {
            for w in l.windows() {
                l.undock(w);
            }
        });
    }

    pub fn command(&mut self, command: Command) {
        match command {
            Command::Everything => self.look(|c, l| c.toggle(l.root(), l)),
            Command::Out => self.look(|c, l| c.step_out(l)),
            Command::In => {
                // With only pictures in view, the window in use may be somewhere else.
                let (layout, at) = (&self.desk.layout, self.desk.camera.at());
                let recent = self.desk.recent.iter().filter_map(|&w| layout.node_of(w));
                let mut leaves = std::iter::once(self.focused_leaf()).chain(recent);
                let is_here = |&id: &NodeId| layout.shows(id) && layout.path(id).contains(&at);
                if let Some(leaf) = leaves.find(is_here) {
                    self.look(|c, l| c.step_in(l, leaf));
                }
            }
            Command::Sideways(side) => self.look(|c, l| c.sideways(l, side)),
            Command::Back => self.look(|c, l| c.back(l)),
            Command::Forward => self.look(|c, l| c.forward(l)),
            Command::Focused => {
                let focused = self.focused_leaf();
                self.look(|c, l| match l.sole(c.at()) == focused {
                    true => c.leave(l),
                    false => c.go(focused),
                });
            }
            Command::Tab(next) => {
                let leaf = self.focused_leaf();
                let tabs = self.desk.layout.tabs(leaf);
                let front = self.desk.layout.window_of(leaf);
                if let Some(i) = tabs.iter().position(|&w| Some(w) == front) {
                    let by = if next { 1 } else { tabs.len() - 1 };
                    self.select(tabs[(i + by) % tabs.len()]);
                }
            }
            Command::View(i) => {
                let view = self.desk.camera.views.get(i).map(|v| v.node);
                if let Some(node) = view.filter(|&id| self.desk.layout.shows(id)) {
                    self.look(|c, _| c.go(node));
                }
            }
            // The manager does the others.
            _ => {}
        }
    }

    /// What to call what is in view, until the user types something better.
    pub fn name_of_view(&self) -> String {
        let at = self.desk.layout.sole(self.desk.camera.at());
        if at == self.desk.layout.root() {
            return "Everything".into();
        }
        if at == self.desk.layout.desktop() {
            return "Desktop".into();
        }
        let window = self.desk.layout.window_of(at);
        window.map_or("Space".into(), win::title)
    }

    /// The leaf that has the window in use. Floating windows are all on the Desktop.
    fn focused_leaf(&self) -> NodeId {
        let from = Some(top_owner(win::foreground())).filter(|w| self.desk.windows.contains_key(w));
        let w = from.or_else(|| self.desk.recent.first().copied());
        w.and_then(|w| self.desk.layout.node_of(w))
            .unwrap_or(self.desk.layout.desktop())
    }

    pub fn wheel(&mut self, zoom_in: bool) {
        // One turn of a wheel sends several of these, and a trackpad sends a stream.
        let wait = Duration::from_millis(200);
        let is_early = self.wheel.is_some_and(|at| at.elapsed() < wait);
        if !self.is_active() || is_early {
            return;
        }
        self.wheel = Some(Instant::now());
        if zoom_in {
            let (point, scene) = (win::cursor(), self.scene());
            let Some(&(leaf, _)) = scene.leaves.iter().find(|(_, r)| r.contains(point)) else {
                return;
            };
            self.look(|c, l| c.step_in(l, leaf));
        } else {
            self.look(|c, l| c.step_out(l));
        }
    }

    /// The monitor may have another size, place or scale now.
    pub fn set_monitor(&mut self, to: &Monitor) {
        if (to.all, to.area, to.dpi) == (self.all, self.area, self.dpi) {
            // It may be the change between light and dark.
            self.redraw = Some(Instant::now());
            return;
        }
        (self.all, self.dpi) = (to.all, to.dpi);
        let before = std::mem::replace(&mut self.area, to.area);
        for desk in self.desks.values_mut().chain([&mut self.desk]) {
            for (&w, window) in &mut desk.windows {
                window.home = float_place(window.home, before, to.area).0;
                window.fit_to(w, to.dpi);
            }
        }
        self.motion = None;
        self.stage.set_area(to.area);
        self.show(false);
    }

    // Changes

    /// Move the camera, then show the result and give focus to something in view.
    pub fn look(&mut self, f: impl FnOnce(&mut Camera, &Layout)) {
        // This is newer than what a window asked for by coming to the front.
        self.reveal = None;
        let before = self.desk.camera.at();
        f(&mut self.desk.camera, &self.desk.layout);
        if self.desk.camera.at() != before {
            self.claim = true;
            (self.desk.resume, self.desk.filled) = (None, None);
            self.leave_view();
            self.refocus = true;
            self.show(true);
        }
    }

    /// What floats over a view stays behind when the camera moves on.
    fn leave_view(&mut self) {
        self.desk.windows.values_mut().for_each(|w| w.over = false);
    }

    fn change(&mut self, f: impl Fn(&mut Layout)) {
        self.edit(f);
        self.show(true);
    }

    /// The same, without showing it yet.
    fn edit(&mut self, f: impl Fn(&mut Layout)) {
        if self.gap_drag.take().is_some() | self.tab_drag.take().is_some() {
            self.refocus = true;
            self.stage.capture(false);
        }
        // A window may close while another is being dragged. The drag's own copies need it too.
        let copies = self.drag.iter_mut().flat_map(|d| {
            let (layout, camera) = &mut d.before;
            [(layout, camera)]
                .into_iter()
                .chain(d.rest.as_mut().map(|(layout, camera)| (layout, camera)))
        });
        for (layout, camera) in copies.chain([(&mut self.desk.layout, &mut self.desk.camera)]) {
            let before = layout.clone();
            f(layout);
            camera.follow(&before, layout);
        }
    }

    /// A window that is new to us, on this monitor.
    pub fn add(&mut self, w: WindowId) {
        let (bounds, resizable) = (win::bounds(w), win::is_resizable(w));
        let window = Window {
            home: bounds,
            place: Place::of(w),
            ours: false,
            full: full(w),
            lost: None,
            fills: false,
            told: false,
            can_fill: true,
            unsure: None,
            over: self.desktop_view().is_none() || !self.is_bare() && win::is_maximised(w),
            min: smallest(w, resizable, self.dpi),
            resizable,
            how: How::Real,
            now: bounds,
            icon: None,
            small: None,
            asked: bounds,
            refused: 0,
            known: win::known(w),
            fresh: Some(Instant::now()),
            stands_for: None,
        };
        self.desk.windows.insert(w, window);
        self.desk.recent.push(w);
    }

    /// Take over a window from another monitor, or from another virtual desktop.
    pub fn adopt(&mut self, w: WindowId, mut window: Window) {
        window.fit_to(w, self.dpi);
        window.look(w);
        window.over = !window.ours && self.desktop_view().is_none();
        self.desk.windows.insert(w, window);
        self.desk.used(w);
        // Until the monitor it came from says otherwise, both have it, so its place is never lost.
        self.save_places();
    }

    /// Some windows get their title, or their final one, only after they open.
    pub fn renamed(&mut self, w: WindowId) {
        if let Some(window) = self.desk.windows.get_mut(&w) {
            window.known = now_known(w, window);
        }
        if let Some(leaf) = self.desk.layout.node_of(w) {
            if self.desk.layout.tabs(leaf).len() > 1 {
                let soon = Instant::now() + Duration::from_millis(100);
                self.redraw.get_or_insert(soon);
            }
            self.shared.save_title();
        }
    }

    pub fn minimised(&mut self, w: WindowId) {
        self.shared.closed.set(Some(Instant::now()));
        self.refocus = true;
        let is_docked = self.desk.layout.node_of(w).is_some();
        if let Some(window) = self.desk.windows.get_mut(&w) {
            window.how = if is_docked { How::Covered } else { How::Real };
            (window.fills, window.told) = (false, false);
        }
        if is_docked {
            self.change(|l| l.set_hidden(w, true));
        } else if self.motion.is_none() && self.stage.is_visible() {
            self.settle();
        }
    }

    pub fn unminimised(&mut self, w: WindowId) {
        if let Some(node) = self.desk.layout.node_of(w) {
            self.set_now(w, win::bounds(w));
            self.edit(|l| l.set_hidden(w, false));
            if win::is_maximised(w) && self.drag.is_none() {
                self.fill(w, node);
            } else {
                self.show(true);
            }
            return;
        }
        let is_over = self.desktop_view().is_none() && win::foreground() == w;
        let Some(window) = self.desk.windows.get_mut(&w) else {
            return;
        };
        window.now = win::bounds(w);
        window.over = is_over;
        if window.ours || self.stage.is_visible() {
            self.show(true);
        }
    }

    pub fn forget(&mut self, w: WindowId) -> Option<Window> {
        self.reveal.take_if(|(_, r)| *r == w);
        self.desk.forget(w)
    }

    /// A window closed, or its app hid it, or it went to another virtual desktop. Returns where it
    /// came from when it was being dragged from another monitor.
    pub fn remove(&mut self, w: WindowId) -> Option<Came> {
        let window = self.forget(w)?;
        // It may come back, and nothing else knows where it was.
        window.put_back(w);
        // Closed while it was being dragged. The others had made room for it.
        let dragged = self.drag.take_if(|d| d.window == w);
        let was_dragged = dragged.is_some();
        let mut came = None;
        if let Some(d) = dragged {
            (self.desk.layout, self.desk.camera) = d.before;
            came = d.came;
            self.stage.capture(false);
        }
        self.shared.closed.set(Some(Instant::now()));
        self.refocus = true;
        if was_dragged || self.desk.layout.node_of(w).is_some() {
            // An app can open with a window that only asks to sign in, or says that it starts. The
            // place then waits for the next one.
            let next = window.stands_for.filter(|_| self.desk.is_returning());
            let next = next.map(|known| {
                let id = saved::waiting_id();
                self.desk.waiting.insert(id, known);
                Tab {
                    window: id,
                    hidden: true,
                }
            });
            self.change(|l| match next {
                Some(tab) => l.replace(w, tab),
                None => {
                    l.undock(w);
                }
            });
        } else if self.motion.is_none() && self.stage.is_visible() {
            self.settle();
        }
        self.save_places();
        came
    }

    fn set_now(&mut self, w: WindowId, now: Rect) {
        if let Some(window) = self.desk.windows.get_mut(&w) {
            window.now = now;
        }
    }

    // Focus

    pub fn activated(&mut self, w: WindowId, is_dragging: bool) {
        if self
            .desk
            .windows
            .get(&w)
            .is_some_and(|w| w.how == How::Real)
        {
            self.desk.used(w);
        } else if !is_dragging {
            self.reveal = Some((Instant::now() + Duration::from_millis(120), w));
        }
    }

    /// The user went to a window that is not in use, with Alt+Tab or the taskbar. Show the largest
    /// view that it is usable in.
    fn reveal(&mut self, w: WindowId) {
        if self
            .shared
            .closed
            .get()
            .is_some_and(|at| at.elapsed() < AFTER_CLOSE)
        {
            self.focus_in_view();
            return;
        }
        self.desk.used(w);
        let is_back = |node| self.desk.layout.window_of(node) != Some(w);
        if self.desk.layout.node_of(w).is_some_and(is_back) {
            self.select(w);
        }
        let to = match self.desk.layout.node_of(w) {
            Some(node) => {
                let path = self.desk.layout.path(node);
                // A tab that was in the back may be usable right here.
                let here = Some(self.desk.camera.at()).filter(|at| path.contains(at));
                here.into_iter()
                    .chain(path)
                    .find(|&at| self.is_usable(node, at))
                    .unwrap_or(node)
            }
            None => self.desk.layout.desktop(),
        };
        self.look(|c, _| c.go(to));
    }

    /// Bring a tab to the front of the ones it shares a place with.
    fn select(&mut self, w: WindowId) {
        self.reveal = None;
        self.claim = true;
        self.desk.used(w);
        self.desk.layout.bring(w);
        self.refocus = true;
        self.show(true);
    }

    fn is_usable(&self, node: NodeId, at: NodeId) -> bool {
        let scene = Scene::new(&self.desk.layout, at, self.area, self.dpi);
        let place = scene.place(node).map(|(_, r)| r);
        let window = self
            .desk
            .layout
            .window_of(node)
            .and_then(|w| self.desk.windows.get(&w));
        node == self.desk.layout.sole(at)
            || place
                .zip(window)
                .is_some_and(|(r, w)| fit(r, w.min, self.dpi) == Fit::Real)
    }

    /// Keep the keyboard on something the user can see.
    pub fn focus_in_view(&mut self) {
        let claim = std::mem::take(&mut self.claim);
        let real = |w: &WindowId| {
            let window = self.desk.windows.get(w).filter(|_| !win::is_minimised(*w));
            window.is_some_and(|w| w.how == How::Real)
        };
        let is_over = |w: &WindowId| self.desk.windows.get(w).is_some_and(|w| w.over);
        let alone = self
            .desk
            .layout
            .window_of(self.desk.layout.sole(self.desk.camera.at()));
        let now = top_owner(win::foreground());
        let is_ours = self.desk.windows.contains_key(&now) || self.stage.owns(now);
        let is_good = if is_ours {
            real(&now)
        } else {
            // Our menu leaves it on a window that nobody can see.
            let is_menu = now == self.shared.tray.owner() as WindowId;
            // Another monitor may have the keyboard, unless the user did something here.
            now != 0 && !is_menu && !win::is_shell(now) && (!claim || self.has(now))
        };
        if is_good && alone.is_none_or(|w| w == now || is_over(&now)) {
            return;
        }
        let next = alone.or_else(|| self.desk.recent.iter().copied().find(real));
        if let Some(w) = next {
            win::activate(w);
        } else if !self.is_bare() {
            // Nothing here takes typing. A covered window would.
            self.focus_backdrop();
        } else {
            win::activate(win::desktop());
        }
    }

    /// The backdrop ignores the keyboard, apart from Esc during a drag.
    fn focus_backdrop(&self) {
        win::activate(self.stage.id());
    }

    // Showing

    fn scene(&self) -> Scene {
        Scene::new(
            &self.desk.layout,
            self.desk.camera.at(),
            self.area,
            self.dpi,
        )
    }

    /// Whether a window that is not in the layout is on this monitor.
    fn has(&self, w: WindowId) -> bool {
        self.all.contains(win::bounds(w).center())
    }

    /// The window being moved or resized by the user. Nothing else moves it.
    fn held(&self) -> Option<WindowId> {
        self.drag
            .as_ref()
            .filter(|d| d.rest.is_some() || d.resizing || d.grip.is_some())
            .map(|d| d.window)
    }

    /// The picture being dragged, and where it is now.
    fn held_picture(&self) -> Option<(WindowId, Rect)> {
        let d = self.drag.as_ref().filter(|d| d.grip.is_some())?;
        Some((d.window, self.desk.windows.get(&d.window)?.now))
    }

    /// The Desktop on its own is the user's real desktop, so there is no backdrop.
    fn is_bare(&self) -> bool {
        self.desk.layout.sole(self.desk.camera.at()) == self.desk.layout.desktop()
    }

    /// Where the Desktop is on the screen. None when the camera looks at something else.
    fn desktop_view(&self) -> Option<Rect> {
        if self.is_bare() {
            return Some(self.area);
        }
        let desktop = self.desk.layout.desktop();
        let leaves = self.scene().leaves;
        let (_, r) = leaves.into_iter().find(|(id, _)| *id == desktop)?;
        r.intersects(&self.area).then_some(r)
    }

    fn targets(&self) -> Vec<Target> {
        let scene = self.scene();
        let place = |id| scene.place(id).map(|(_, r)| r);
        let pane = place(self.desk.layout.desktop()).unwrap_or(self.area);
        let held = self.held();
        let mut out = Vec::new();
        for (&w, window) in &self.desk.windows {
            if Some(w) == held || self.is_video(w) {
                continue;
            }
            let target = match self.desk.layout.node_of(w) {
                Some(node) => match place(node) {
                    Some(r) if self.desk.layout.tabs(node).contains(&w) => {
                        let mut target = self.docked(w, window, node, r);
                        // It gets its size as well, so that it is ready when its tab is picked.
                        target.back = self.desk.layout.window_of(node) != Some(w);
                        if target.back && target.how != How::Away {
                            target.how = How::Covered;
                        } else if self.is_full(w, window, node) {
                            target.to = self.area;
                            target.full = true;
                        }
                        target
                    }
                    _ => continue,
                },
                None if win::is_cloaked(w) || win::is_minimised(w) => continue,
                None => self.floating(w, window, pane),
            };
            out.push(target);
        }
        out
    }

    /// Whether a docked window has the screen to itself. Tabs keep their row above them, until the
    /// user maximises one.
    fn is_full(&self, w: WindowId, window: &Window, node: NodeId) -> bool {
        let is_alone = node == self.desk.layout.sole(self.desk.camera.at());
        let has_row = self.desk.layout.tabs(node).len() > 1;
        let is_filled = self.desk.filled.is_some_and(|(leaf, _)| leaf == node);
        is_alone && (!has_row || is_filled) && window.can_fill && win::can_maximise(w)
    }

    /// Whether it is a video or a game that covers this monitor. A maximised window can be as large
    /// as that when the taskbar hides itself.
    fn is_video(&self, w: WindowId) -> bool {
        let fills = self.desk.windows.get(&w).is_some_and(|w| w.fills);
        let is_large = fills && self.area == self.all && win::is_maximised(w);
        win::is_fullscreen(w, self.all) && !is_large
    }

    /// Past the edge of the screen, where docked windows are while the Desktop is on its own.
    pub fn past(&self) -> f64 {
        win::far_right() + 4.0 * self.area.w
    }

    /// Bring a window here that opened there.
    pub fn fetch(&self, w: WindowId) {
        let (is, all) = (win::bounds(w), self.area);
        win::place(w, centred(all, is.w.min(all.w), is.h.min(all.h)), true);
    }

    fn docked(&self, window: WindowId, w: &Window, node: NodeId, r: Rect) -> Target {
        if self.is_bare() {
            let past = Rect {
                x: self.past(),
                ..win::bounds(window)
            };
            return Target {
                window,
                to: r,
                how: How::Away,
                full: false,
                real: Some((past, false)),
                back: false,
            };
        }
        if !r.intersects(&self.area) {
            return Target {
                window,
                to: r,
                how: How::Covered,
                full: false,
                real: None,
                back: false,
            };
        }
        let fits = if node == self.desk.layout.sole(self.desk.camera.at()) {
            Fit::Real
        } else {
            fit(r, w.min, self.dpi)
        };
        let (how, scale) = match fits {
            Fit::Real => (How::Real, 1.0),
            Fit::Picture { scale } => (How::Picture, scale),
            Fit::Icon => {
                return Target {
                    window,
                    to: r,
                    how: How::Icon,
                    full: false,
                    real: None,
                    back: false,
                };
            }
        };
        // A window that can't have the shape of its place sits in the middle of it.
        let (width, height) = match how {
            _ if !w.resizable => w.min,
            How::Picture => behind_picture(r, w.min, self.area, scale),
            _ => (r.w, r.h),
        };
        let to = centred(r, width * scale, height * scale);
        let real = self.on_screen(Rect {
            w: width,
            h: height,
            ..to
        });
        Target {
            window,
            to,
            how,
            full: false,
            real: Some((real, w.resizable)),
            back: false,
        }
    }

    fn floating(&self, window: WindowId, w: &Window, pane: Rect) -> Target {
        if w.over {
            return Target {
                window,
                to: w.now,
                how: How::Real,
                full: false,
                real: None,
                back: false,
            };
        }
        let pane = if self.is_bare() { self.area } else { pane };
        let (to, scale) = float_place(w.home, self.area, pane);
        if !self.is_bare() && !to.intersects(&self.area) {
            return Target {
                window,
                to,
                how: How::Covered,
                full: false,
                real: None,
                back: false,
            };
        }
        // One that the user maximised stays so. One that had the screen to itself does not.
        let is_free = w.fills || w.told || !win::is_maximised(window);
        if scale == 1.0 {
            let real = is_free.then_some((to, w.resizable));
            return Target {
                window,
                to,
                how: How::Real,
                full: false,
                real,
                back: false,
            };
        }
        let how = if fit(to, (f64::MAX, f64::MAX), self.dpi) == Fit::Icon {
            How::Icon
        } else {
            How::Picture
        };
        let real = (how == How::Picture && is_free).then(|| (self.on_screen(w.home), w.resizable));
        Target {
            window,
            to,
            how,
            full: false,
            real,
            back: false,
        }
    }

    fn on_screen(&self, r: Rect) -> Rect {
        let is_large = r.w > self.area.w || r.h > self.area.h;
        let monitors: Vec<_> = match is_large {
            true => win::monitors().iter().map(|m| m.all).collect(),
            false => Vec::new(),
        };
        on_screen(r, self.area, &monitors)
    }

    /// Whether a video or a game that fills this monitor is in use.
    pub fn is_watching(&self) -> bool {
        let front = win::foreground();
        self.is_video(front) && !win::is_shell(front) && !self.stage.owns(front) && self.has(front)
    }

    pub fn show(&mut self, animate: bool) {
        self.grown = None;
        // The user made it small, and this must not undo that.
        if let Some((_, w)) = self.left.take() {
            self.leave_full(w);
        }
        self.let_go();
        // One can also come from a layout on another virtual desktop.
        let is_away = |w: &Window| w.how != How::Real || w.ours && w.asked != w.home;
        let is_moved = self.desk.windows.values().any(is_away);
        if !self.stage.is_visible() && self.is_bare() && !is_moved {
            self.save_places();
            return;
        }
        self.read_places();
        let targets = self.targets();
        for t in targets.iter().filter(|t| t.real.is_some()) {
            if let Some(w) = self.desk.windows.get_mut(&t.window) {
                w.ours = true;
            }
        }
        for t in targets.iter().filter(|t| t.back) {
            if let Some(w) = self.desk.windows.get_mut(&t.window)
                && !is_seen(w.how)
            {
                w.now = t.to;
            }
        }
        let is_moving = |t: &Target| !is_near(self.desk.windows[&t.window].now, t.to);
        // The motion covers the screen, and that must not show over a video or a game.
        let animate = animate && !self.is_watching() && targets.iter().any(is_moving);
        // Before anything moves, because fractalWM can be killed at any point after this.
        self.save_places();
        if animate {
            self.start_motion(&targets);
        }
        for t in &targets {
            let is_docked = self.desk.layout.node_of(t.window).is_some();
            let is_full = win::is_maximised(t.window);
            let window = &self.desk.windows[&t.window];
            let is_home = |to| !is_docked && t.how == How::Real && to == window.home;
            let stays = t.real.is_some_and(|(to, _)| is_home(to)) && window.place.maximised;
            // It may still be on its way to being maximised.
            let is_or_will = is_full || window.fills && window.told;
            let ends = is_or_will && !t.full && !stays && (is_docked || window.fills);
            if ends {
                win::restore(t.window);
            }
            match t.real {
                Some(_) if t.full && is_full => {}
                Some(_) if t.full => {
                    // Windows maximises it on the monitor that it is on.
                    if window.how == How::Away || !self.has(t.window) {
                        win::place(t.window, self.on_screen(window.home), window.resizable);
                    }
                    win::maximise(t.window);
                }
                Some((to, _)) if is_home(to) => window.go_home(t.window),
                Some((to, resize)) => win::place(t.window, to, resize),
                None => {}
            }
            if let Some(w) = self.desk.windows.get_mut(&t.window) {
                if ends || t.full != is_full && t.full {
                    w.told = true;
                }
                if w.fills != t.full {
                    (w.fills, w.refused) = (t.full, 0);
                }
                w.how = t.how;
                w.over &= self.desk.layout.node_of(t.window).is_none();
                if w.asked != t.to {
                    w.asked = t.to;
                    w.refused = 0;
                }
                if !animate {
                    w.now = t.to;
                }
                if t.how == How::Icon && w.icon.is_none() {
                    w.icon = Some(Icon::of(t.window, 32.0 * self.dpi));
                }
            }
        }
        if !animate {
            self.motion = None;
            self.settle();
        }
    }

    /// Cover everything with pictures of the windows where they are now. The real ones go to
    /// their new places behind that.
    fn start_motion(&mut self, targets: &[Target]) {
        let stack = win::stack();
        let depth = |w| stack.iter().position(|&s| s == w);
        // A tab that goes to the back is still seen, under the one that takes its place.
        let mut seen: Vec<_> = targets.iter().collect();
        seen.retain(|t| !t.back || is_seen(self.desk.windows[&t.window].how));
        seen.sort_by_key(|t| (!t.back, std::cmp::Reverse(depth(t.window))));
        let mut moves: Vec<_> = seen
            .iter()
            .map(|t| (t.window, self.desk.windows[&t.window].now, t.to))
            .collect();
        moves.retain(|(_, from, to)| from.intersects(&self.area) || to.intersects(&self.area));
        let mut start: Vec<_> = moves.iter().map(|&(w, from, _)| (w, from)).collect();
        let held_picture = self.held_picture();
        start.extend(held_picture);
        self.unhover();
        self.stage.show_pictures(&start);
        self.draw_marks(true);
        let held = self.held().filter(|_| held_picture.is_none());
        match held.or(self.shared.held.get()) {
            Some(held) => {
                self.stage.show_below(held);
                // The backdrop goes to the bottom when an administrator window is held, and then
                // the windows that are out of view are above it too.
                let all = win::is_refused(held);
                let moving = |w: &WindowId| moves.iter().any(|(m, ..)| m == w);
                let is_out = |w: &WindowId| {
                    let window = self.desk.windows.get(w);
                    all && window.is_some_and(|w| w.how == How::Covered)
                };
                let mut down = stack.clone();
                down.retain(|w| {
                    let owner = top_owner(*w);
                    moving(w) || (moving(&owner) || is_out(&owner)) && self.can_sink(*w)
                });
                // From the bottom up, so that a dialog stays in front of its window.
                for &w in down.iter().rev() {
                    win::stack_below(w, self.stage.id(), self.stage.id());
                }
            }
            None => self.stage.show_below(HWND_TOPMOST as WindowId),
        }
        unsafe { DwmFlush() };
        self.motion = Some(Motion {
            start: Instant::now(),
            moves,
            is_done: false,
        });
    }

    /// Draw the next frame of a motion. False when nothing moves. After Windows has shown it, call
    /// `stepped`.
    pub fn step(&mut self) -> bool {
        let Some(motion) = &mut self.motion else {
            return false;
        };
        let t = (motion.start.elapsed().as_secs_f64() / MOTION.as_secs_f64()).min(1.0);
        motion.is_done = t >= 1.0;
        let eased = 1.0 - (1.0 - t).powi(3);
        for &(w, from, to) in &motion.moves {
            let r = between(from, to, eased);
            self.stage.move_picture(w, r);
            if let Some(window) = self.desk.windows.get_mut(&w) {
                window.now = r;
            }
        }
        true
    }

    pub fn stepped(&mut self) {
        if self.motion.take_if(|m| m.is_done).is_some() {
            self.settle();
        }
    }

    /// Everything is in its place. Bring the usable windows out, and leave the pictures.
    fn settle(&mut self) {
        self.restack();
        if self.is_bare() && self.held().is_none() {
            self.stage.hide();
            self.let_go();
            self.save_places();
        } else {
            self.pile = win::stack();
            self.pile.reverse();
            self.pile.retain(|w| {
                let window = self.desk.windows.get(w);
                window.is_some_and(|w| matches!(w.how, How::Picture | How::Icon))
            });
            let mut pictures = self.behind();
            pictures.extend(self.piled(How::Picture));
            pictures.retain(|(w, _)| Some(*w) != self.held());
            pictures.extend(self.held_picture());
            self.stage.show_pictures(&pictures);
            self.draw_marks(false);
        }
        self.check_sizes = Some(Instant::now() + Duration::from_millis(250));
        self.shared.save_soon();
        if std::mem::take(&mut self.refocus) {
            self.focus_in_view();
        }
    }

    /// What shows behind a window that has the screen to itself, once the user makes it small. Windows
    /// does that at once, so pictures of the others are there already.
    fn behind(&mut self) -> Vec<(WindowId, Rect)> {
        let layout = &self.desk.layout;
        let node = layout.sole(self.desk.camera.at());
        let fills = |w: &WindowId| self.desk.windows.get(w).is_some_and(|w| w.fills);
        let Some(full) = layout.window_of(node).filter(fills) else {
            return Vec::new();
        };
        let camera = self.desk.camera.clone();
        self.go_behind(node);
        let mut targets = self.targets();
        self.desk.camera = camera;
        targets.retain(|t| {
            let is_over = self.desk.windows[&t.window].over;
            t.window != full && !t.back && !is_over && matches!(t.how, How::Real | How::Picture)
        });
        let place = |w| targets.iter().find(|t| t.window == w).map(|t| (w, t.to));
        win::stack().into_iter().rev().filter_map(place).collect()
    }

    /// Whether a window can be in the way of others. One that stays on top would not do that any more
    /// after it went down.
    fn can_sink(&self, w: WindowId) -> bool {
        !self.stage.owns(w)
            && win::is_visible(w)
            && !win::is_minimised(w)
            && !win::is_topmost(w)
            && !win::is_shell(w)
            && !win::is_cloaked(w)
    }

    /// Put the backdrop below everything that is in use, and the rest below the backdrop. Only
    /// windows that go down are moved, because Windows may refuse to raise one.
    fn restack(&self) {
        let mut lowest = None;
        let mut sink = Vec::new();
        for w in win::stack() {
            if !self.can_sink(w) {
                continue;
            }
            match self.desk.windows.get(&top_owner(w)).map(|w| w.how) {
                Some(How::Picture | How::Icon | How::Covered) => sink.push(w),
                Some(How::Away) => {}
                Some(How::Real) => lowest = Some(w),
                // Windows on the other monitors are none of our business.
                None if self.has(w) => lowest = Some(w),
                None => {}
            }
        }
        let above = match lowest {
            Some(lowest) => self.stage.outlines_below(lowest),
            None => {
                self.stage.show_below(HWND_NOTOPMOST as WindowId);
                self.stage.id()
            }
        };
        // From the bottom up, each directly below the same window, so that they keep their order.
        for &w in sink.iter().rev() {
            win::stack_below(w, above, self.stage.id());
        }
        if lowest.is_some() {
            self.stage.show();
        }
    }

    fn draw_marks(&mut self, moving: bool) {
        let scene = self.scene();
        let mut tabs = scene.tabs(&self.desk.layout);
        tabs.retain(|(_, r)| r.intersects(&self.area));
        for (w, _) in &tabs {
            if let Some(window) = self.desk.windows.get_mut(w)
                && window.small.is_none()
            {
                window.small = Some(Icon::of(*w, 16.0 * self.dpi));
            }
        }
        let mut marks = Vec::new();
        let strips = scene
            .strips
            .iter()
            .filter(|(_, r)| r.intersects(&self.area));
        marks.extend(strips.map(|(_, r)| Mark::Strip(*r)));
        let slid = self.tab_drag.as_ref().and_then(|t| {
            let (r, _) = scene.slide(&self.desk.layout, t.window, win::cursor().0 - t.grip)?;
            Some((t.window, r))
        });
        let others = tabs
            .iter()
            .filter(|(w, _)| slid.is_none_or(|(s, _)| s != *w));
        for (w, place) in others.copied().chain(slid) {
            let is_hovered = slid.is_some_and(|(s, _)| s == w)
                || [Part::Tab(w), Part::Close(w)]
                    .map(Some)
                    .contains(&self.hover);
            let leaf = self.desk.layout.node_of(w);
            if let Some(icon) = self.desk.windows.get(&w).and_then(|w| w.small.as_ref()) {
                marks.push(Mark::Tab {
                    place,
                    icon,
                    title: win::title(w),
                    is_front: leaf.and_then(|id| self.desk.layout.window_of(id)) == Some(w),
                    is_hovered,
                    is_closing: self.hover == Some(Part::Close(w)),
                    can_close: !win::is_refused(w),
                });
            }
        }
        if !moving {
            for (w, r) in self.piled(How::Icon) {
                if let Some(icon) = &self.desk.windows[&w].icon {
                    marks.push(Mark::Icon(r, icon, win::title(w)));
                }
            }
            if let Some(Part::Picture(w)) = self.hover
                && let Some(w) = self.desk.windows.get(&w)
            {
                marks.push(Mark::Hover(w.now));
            }
        }
        let moved = self.drag.as_ref().filter(|d| d.rest.is_some());
        if let Some(d) = moved
            && let Some(node) = self.desk.layout.node_of(d.window)
            && let Some((leaf, _)) = scene.place(node)
        {
            let tab = tabs.iter().find(|(w, _)| *w == d.window);
            marks.push(Mark::Slot(tab.map_or(leaf, |(_, r)| *r)));
        }
        self.stage.draw(&marks, win::accent(), self.dpi);
    }

    /// An app may refuse a size. Learn what it does accept, and lay out again with that.
    fn look_at_sizes(&mut self) {
        self.let_go();
        self.save_places();
        let mut again = false;
        let held = self.held();
        // On a monitor with another scale, Windows changes the size of a window that just arrived.
        for (&w, window) in &mut self.desk.windows {
            let is_home = window.ours
                && window.how == How::Real
                && window.refused == 0
                && window.asked == window.home
                && self.desk.layout.node_of(w).is_none()
                && Some(w) != held
                && !win::is_minimised(w);
            if is_home {
                window.refused = 1;
                window.go_home(w);
                again = true;
            }
        }
        for (&w, window) in &mut self.desk.windows {
            let skip = window.how != How::Real
                || Some(w) == held
                || self.desk.layout.node_of(w).is_none()
                || win::is_minimised(w);
            let is_full = win::is_maximised(w);
            let is_large = window.fills && self.area == self.all && is_full;
            let is_video = win::is_fullscreen(w, self.all) && !is_large;
            if skip || is_video {
                continue;
            }
            if window.fills != is_full {
                match window.refused {
                    // The user is changing it.
                    _ if !window.told => {}
                    0 => {
                        window.refused = 1;
                        let tell = if window.fills {
                            win::maximise
                        } else {
                            win::restore
                        };
                        tell(w);
                        again = true;
                    }
                    1 if !win::answers(w) => again = true,
                    // Its place is as large as the screen then, so that is what it gets.
                    _ => {
                        window.can_fill = !window.fills;
                        window.refused = if window.fills { 2 } else { 3 };
                        window.told = false;
                    }
                }
                continue;
            }
            window.told = false;
            if is_full || !window.resizable {
                continue;
            }
            let (is, asked) = (win::bounds(w), window.asked);
            let sides = [
                is.x - asked.x,
                is.y - asked.y,
                is.w - asked.w,
                is.h - asked.h,
            ];
            let refused = sides.iter().any(|by| by.abs() > 4.0);
            match (refused, window.refused) {
                (false, _) => window.refused = 0,
                // It may only be slow. Ask once more before believing it.
                (true, 0) => {
                    window.refused = 1;
                    win::place(w, asked, true);
                    again = true;
                }
                (true, 1) if !win::answers(w) => again = true,
                (true, 1) => {
                    window.refused = 3;
                    if is.w > asked.w + 4.0 {
                        window.min.0 = is.w;
                        window.refused = 2;
                    }
                    if is.h > asked.h + 4.0 {
                        window.min.1 = is.h;
                        window.refused = 2;
                    }
                }
                _ => {}
            }
        }
        if again {
            self.check_sizes = Some(Instant::now() + Duration::from_millis(400));
        } else if self.desk.windows.values().any(|w| w.refused == 2) {
            self.desk
                .windows
                .values_mut()
                .filter(|w| w.refused == 2)
                .for_each(|w| w.refused = 3);
            self.show(true);
        }
    }

    // Places

    /// A floating window that is home again is the user's to move. Its app may take a while to
    /// get there, so this looks where it really is.
    fn let_go(&mut self) {
        let held = self.held();
        for (&w, window) in &mut self.desk.windows {
            let is_sent_home = window.ours
                && !window.fills
                && window.asked == window.home
                && self.desk.layout.node_of(w).is_none()
                && Some(w) != held
                && window.unsure.is_none_or(|until| until <= Instant::now())
                && !win::is_minimised(w);
            // One that was maximised may be as large as that and still not maximised again.
            let is_in_place = || !window.place.maximised && is_near(win::bounds(w), window.home);
            let is_full = !window.told && win::is_maximised(w);
            if is_sent_home && (is_full || is_in_place()) {
                window.ours = false;
                // It may have been maximised all along with another normal size, and Windows does
                // not tell when only that changes.
                if window.place.maximised && window.full.is_some() {
                    window.full = Some(window.place.moved_to(w, window.home));
                }
            }
        }
    }

    /// Explorer made a new desktop window, so the wallpaper needs a new picture. That lands on top
    /// of the pictures of the windows, so those are made again too.
    pub fn explorer_is_back(&mut self) {
        self.stage.show_wallpaper();
        if self.stage.is_visible() {
            self.show(false);
        }
    }

    /// See where the user left the windows that fractalWM has not moved.
    fn read_places(&mut self) {
        // A window that is being dragged was read when the drag began.
        let held = self.held();
        for (&w, window) in &mut self.desk.windows {
            if window.ours || Some(w) == held || win::is_minimised(w) {
                continue;
            }
            window.home = win::bounds(w);
            window.asked = window.home;
            window.place = Place::of(w);
            if window.how == How::Real {
                window.now = window.home;
            }
        }
    }

    /// Note where the windows go back to that fractalWM has moved.
    pub fn save_places(&self) {
        let desks = self.desks.values().chain([&self.desk]);
        let places = desks.flat_map(Desk::places).collect();
        self.shared.save_places(&self.name, places);
    }

    // Layouts that come back

    /// A window that the layout waited for is open, or one that is only `alike`.
    pub fn welcome(&mut self, id: WindowId, window: WindowId, alike: bool) {
        let hidden = win::is_minimised(window);
        self.desk.layout.replace(id, Tab { window, hidden });
        let known = self.desk.waiting.remove(&id);
        if let Some(window) = self.desk.windows.get_mut(&window) {
            window.stands_for = known.filter(|_| alike);
        }
    }

    pub fn welcomed(&mut self) {
        self.desk.go_on();
        self.refocus = true;
        self.show(true);
    }

    // Dragging a window

    pub fn start_drag(&mut self, w: WindowId, time: u32) {
        let is_full = win::is_maximised(w);
        let mut from = win::bounds(w);
        let mut was_maximised = is_full;
        self.let_go();
        self.read_places();
        if let Some(window) = self.desk.windows.get_mut(&w) {
            (window.fresh, window.stands_for) = (None, None);
            // Windows makes it small at once, and that may have been seen before this.
            let lost = window
                .lost
                .filter(|(at, _)| at.wrapping_sub(time) as i32 >= 0);
            if let Some(place) = window.full.or(lost.map(|(_, place)| place)) {
                was_maximised = true;
                if !is_full {
                    from = self.area;
                }
                // It may be getting small this very moment, so what was just read can be wrong.
                if !window.ours {
                    (window.home, window.asked) = (from, from);
                    (window.place, window.ours) = (place, true);
                }
            }
        }
        self.drag = Some(Drag {
            window: w,
            from,
            was_maximised,
            before: (self.desk.layout.clone(), self.desk.camera.clone()),
            rest: None,
            resizing: false,
            spot: None,
            since: Instant::now(),
            shown: None,
            grip: None,
            came: None,
        });
    }

    /// Pictures can be rearranged as well. The window itself stays behind the backdrop.
    fn start_picture_drag(&mut self, w: WindowId, grip: (f64, f64), from: Rect) {
        let Some(window) = self.desk.windows.get_mut(&w) else {
            return;
        };
        window.how = How::Picture;
        window.now = from;
        self.drag = Some(Drag {
            window: w,
            from,
            was_maximised: false,
            before: (self.desk.layout.clone(), self.desk.camera.clone()),
            rest: None,
            resizing: false,
            spot: None,
            since: Instant::now(),
            shown: None,
            grip: Some(grip),
            came: None,
        });
        self.unhover();
        set_pointer(IDC_ARROW);
        self.settle();
        // So that Esc reaches the backdrop, and not the app that was in use.
        self.focus_backdrop();
    }

    /// Where the window or picture that is being dragged is now.
    fn dragged_to(&self) -> Option<Rect> {
        let d = self.drag.as_ref()?;
        let Some(grip) = d.grip else {
            return Some(win::bounds(d.window));
        };
        let (x, y) = win::cursor();
        Some(Rect {
            x: d.from.x + x - grip.0,
            y: d.from.y + y - grip.1,
            ..d.from
        })
    }

    pub fn follow_drag(&mut self) {
        if let Some(is) = self.dragged_to() {
            self.follow(is);
        }
    }

    /// The user let go so soon that nobody looked where the window went yet.
    pub fn catch_up(&mut self, w: WindowId) {
        let is_new = |d: &Drag| d.window == w && d.rest.is_none() && !d.resizing;
        if self.drag.as_ref().is_some_and(is_new) && !win::is_button_down() {
            self.follow(win::settled_bounds(w));
        }
    }

    fn follow(&mut self, is: Rect) {
        if let Some((w, _)) = self.held_picture() {
            self.set_now(w, is);
            self.stage.move_picture(w, is);
        }
        let Some(d) = &mut self.drag else { return };
        if d.rest.is_none() {
            let same_size = (is.w - d.from.w).abs() < 2.0 && (is.h - d.from.h).abs() < 2.0;
            let moved = (is.x - d.from.x).hypot(is.y - d.from.y) > 8.0 * self.dpi;
            // A maximised window shrinks when it is dragged. That is still a move.
            if !same_size && !d.was_maximised {
                d.resizing = true;
            }
            if d.resizing {
                self.resize(is);
                return;
            }
            if !moved {
                return;
            }
            let (mut layout, mut camera) = d.before.clone();
            layout.undock(d.window);
            camera.follow(&d.before.0, &layout);
            d.rest = Some((layout, camera));
            if let Some(window) = self.desk.windows.get_mut(&d.window) {
                window.ours = true;
            }
            let was_docked = self.desk.layout.node_of(d.window).is_some();
            if was_docked {
                (self.desk.layout, self.desk.camera) = d.rest.clone().expect("just set");
                self.show(true);
                return;
            }
        }
        let spot = self.spot();
        let Some(d) = &mut self.drag else { return };
        if spot != d.spot {
            d.spot = spot;
            d.since = Instant::now();
        } else if spot != d.shown && d.since.elapsed() >= DWELL {
            let is_docked = |spot| !matches!(spot, None | Some(Drop::Float));
            let changes = is_docked(spot) || is_docked(d.shown);
            d.shown = spot;
            if changes {
                (self.desk.layout, self.desk.camera) = with_drop(d, spot);
                // Until the drop, the window that is there stays in view below the new tab.
                if let (Some(Drop::Tab(node)), Some((rest, _))) = (spot, &d.rest)
                    && let Some(front) = rest.window_of(node)
                {
                    self.desk.layout.bring(front);
                }
                self.show(true);
            }
        }
    }

    /// Where the dragged window would land now.
    fn spot(&self) -> Option<Drop> {
        let (layout, camera) = self.drag.as_ref()?.rest.as_ref()?;
        let scene = Scene::new(layout, camera.at(), self.area, self.dpi);
        // At an edge with a taskbar, the user drags the window onto that.
        let point = Some(win::cursor()).filter(|&at| self.all.contains(at))?;
        scene.drop_at(layout, self.area.nearest(point))
    }

    /// The user let go. Returns where the window came from when it goes back to another monitor.
    pub fn end_drag(&mut self, w: WindowId) -> Option<Came> {
        let spot = self.spot();
        let is = match self.drag.as_ref().filter(|d| d.window == w) {
            Some(d) if d.grip.is_some() => self.dragged_to().unwrap_or(d.from),
            // Only Esc ends a drag while the button is down. The window can still be on its way
            // back then.
            Some(d) if win::is_button_down() => d.from,
            _ => win::settled_bounds(w),
        };
        if self.drag.as_ref().is_some_and(|d| d.resizing) {
            self.resize(is);
        }
        let mut d = self.drag.take_if(|d| d.window == w)?;
        self.set_now(w, is);
        let Some(rest) = d.rest.take() else {
            if self.desk.layout.node_of(w).is_some() {
                self.desk.used(w);
                self.show(true);
            } else {
                if is != d.from {
                    self.moved(w, is);
                } else if d.was_maximised && !win::is_maximised(w) {
                    // Cancelled at once. It gets its size back, as below.
                    self.send_home(w);
                }
                self.let_go();
                self.save_places();
            }
            return None;
        };
        let was_docked = d.before.0.node_of(w).is_some();
        let came = d.came.take();
        d.rest = Some(rest);
        // Esc puts the window back where the drag began. One that was maximised gets its size
        // back, with the borders that Windows hides on a maximised window, but is not maximised.
        let near = if d.was_maximised { 16.0 } else { 2.0 } * self.dpi;
        let back = |by: f64| by.abs() < near;
        let cancelled = back(is.x - d.from.x)
            && back(is.y - d.from.y)
            && (!d.was_maximised || back(is.w - d.from.w) && back(is.h - d.from.h));
        let before = d.before.clone();
        (self.desk.layout, self.desk.camera) = match spot {
            _ if cancelled => d.before,
            None => d.before,
            Some(spot) => with_drop(&d, Some(spot)),
        };
        keep_views(
            (&before.0, &before.1),
            &self.desk.layout,
            &mut self.desk.camera,
            w,
        );
        // Over a view without the Desktop, a window that floats stays where it is let go.
        let is_free = self.is_bare() || self.desktop_view().is_none();
        let was_floating = came
            .as_ref()
            .is_none_or(|c| c.before.0.node_of(w).is_none());
        let stays = spot.is_none() && !was_docked && was_floating && is_free;
        if came.is_some() && (cancelled || spot.is_none() && !stays) {
            return came;
        }
        if cancelled && d.was_maximised {
            if was_docked {
                self.doubt(w);
            } else {
                self.send_home(w);
            }
        }
        if (spot == Some(Drop::Float) || stays) && !cancelled {
            let size = self.desk.windows.get(&w).map(|w| (w.home.w, w.home.h));
            match size.filter(|_| d.grip.is_some()) {
                Some((width, height)) => {
                    // The window is larger than its picture.
                    self.moved(w, self.on_screen(centred(is, width, height)));
                    self.set_now(w, is);
                }
                None => self.moved(w, is),
            }
        }
        // It may have become a picture, and those don't take typing.
        self.refocus = true;
        self.desk.used(w);
        // On the bare Desktop a window that floats before and after is none of our business.
        if was_docked || self.stage.is_visible() || self.desk.layout.node_of(w).is_some() {
            self.show(true);
        } else {
            self.let_go();
            self.save_places();
        }
        None
    }

    /// After a drag that comes to nothing. Windows can be so late with the size it gives back after
    /// Esc that this comes first, so look again when that must be over.
    fn send_home(&mut self, w: WindowId) {
        if let Some(window) = self.desk.windows.get(&w) {
            window.go_home(w);
        }
        self.doubt(w);
    }

    fn doubt(&mut self, w: WindowId) {
        let Some(window) = self.desk.windows.get_mut(&w) else {
            return;
        };
        let until = Instant::now() + UNSURE;
        window.unsure = Some(until);
        window.refused = 0;
        self.check_sizes = Some(until + Duration::from_millis(50));
    }

    /// The user goes on with a drag on another monitor. Returns the drag and its window, with the
    /// layout here as if it had never been.
    pub fn hand_over(&mut self) -> Option<(Drag, Window)> {
        let mut d = self.drag.take()?;
        let mut window = self.forget(d.window)?;
        d.came.get_or_insert(Came {
            monitor: self.name.clone(),
            before: d.before.clone(),
            home: window.home,
        });
        if let Some((layout, camera)) = d.rest.take() {
            (self.desk.layout, self.desk.camera) = (layout, camera);
        }
        window.ours = true;
        Some((d, window))
    }

    /// The other half of that. `from` is the work area of the monitor it comes from.
    pub fn take_over(&mut self, mut d: Drag, mut window: Window, from: Rect) {
        let w = d.window;
        let now = (self.desk.layout.clone(), self.desk.camera.clone());
        d.rest = Some(now.clone());
        window.home = float_place(window.home, from, self.area).0;
        d.before = now;
        if let Some(came) = d.came.take_if(|c| c.monitor == self.name) {
            // Back where it was.
            d.before = came.before;
            window.home = came.home;
        }
        (d.spot, d.shown, d.since) = (None, None, Instant::now());
        let is_picture = d.grip.is_some();
        self.adopt(w, window);
        self.drag = Some(d);
        if is_picture {
            // First show the backdrop, because only a window that shows gets the mouse and Esc.
            self.settle();
            self.stage.capture(true);
            self.focus_backdrop();
        }
    }

    /// A window that was dragged to another monitor comes back.
    pub fn take_back(&mut self, w: WindowId, mut window: Window, came: Came) {
        window.home = came.home;
        window.asked = came.home;
        window.unsure = Some(Instant::now() + UNSURE);
        self.adopt(w, window);
        self.restore_layout(came.before);
        // On the bare Desktop, nothing else brings it back.
        if !self.stage.is_visible() {
            self.send_home(w);
        }
        self.claim = true;
    }

    /// The window that was dragged here is gone again.
    pub fn restore(&mut self) {
        self.save_places();
        self.show(true);
    }

    /// Go back to a layout from before a drag.
    pub fn restore_layout(&mut self, before: (Layout, Camera)) {
        (self.desk.layout, self.desk.camera) = before;
        self.desk.refresh();
        self.refocus = true;
        self.show(true);
    }

    /// The user put a floating window somewhere.
    fn moved(&mut self, w: WindowId, to: Rect) {
        let view = self.desktop_view();
        let home = float_home(to, self.area, view.unwrap_or(self.area));
        let Some(window) = self.desk.windows.get_mut(&w) else {
            return;
        };
        // Its picture was moved. The window itself is still maximised, and stays so.
        if !win::is_maximised(w) {
            window.place = Place::at(w, win::around(w, home));
            window.home = home;
        }
        window.now = to;
        window.asked = to;
        window.ours = true;
        window.over = view.is_none();
    }

    /// The user is dragging the border of a docked window, which is now at `to`. Move the gaps on
    /// those sides along with it.
    fn resize(&mut self, to: Rect) {
        let Some(d) = &self.drag else { return };
        let (from, (before, camera)) = (d.from, &d.before);
        let Some(node) = before.node_of(d.window) else {
            return;
        };
        let near = GAP * self.dpi;
        let scene = Scene::new(before, camera.at(), self.area, self.dpi);
        // With tabs above it, the window is smaller than its place.
        let Some((leaf, _)) = scene.place(node) else {
            return;
        };
        let find = |axis: Axis, edge: f64| {
            let (cx, cy) = leaf.center();
            scene.gaps.iter().find(|g| {
                let l = g.line;
                g.axis == axis
                    && match axis {
                        Axis::Row => (l.x - edge).abs() < near && cy > l.y && cy < l.bottom(),
                        Axis::Column => (l.y - edge).abs() < near && cx > l.x && cx < l.right(),
                    }
            })
        };
        let sides = [
            (Axis::Row, leaf.x, to.x - from.x),
            (Axis::Row, leaf.right(), to.right() - from.right()),
            (Axis::Column, leaf.y, to.y - from.y),
            (Axis::Column, leaf.bottom(), to.bottom() - from.bottom()),
        ];
        let mut layout = before.clone();
        for (axis, edge, by) in sides {
            if by.abs() > 1.0
                && let Some(g) = find(axis, edge)
            {
                layout.move_gap(g.split, g.index, by / g.span);
            }
        }
        if layout != self.desk.layout {
            self.desk.layout = layout;
            self.show(false);
        }
    }

    /// A window moved, or it was maximised, or it is not any more.
    pub fn changed(&mut self, w: WindowId) {
        let is_bare = self.is_bare();
        let node = self.desk.layout.node_of(w);
        let shows = node.is_some_and(|id| self.desk.layout.tabs(id).contains(&w));
        let Some(window) = self.desk.windows.get_mut(&w) else {
            return;
        };
        let was = window.full.is_some();
        window.look(w);
        let is = window.full.is_some();
        if node.is_some() && window.unsure.is_some_and(|until| until > Instant::now()) {
            // After Esc it is Windows that does this, and not the user.
            window.told |= window.fills != is;
        }
        if window.told {
            window.told = window.fills != is;
            return;
        }
        if self.drag.is_some() {
            return;
        }
        match node {
            Some(node) if is && !was && !window.fills && shows => self.fill(w, node),
            // An app that shows a video on the whole screen may do this on the way there.
            Some(_) if !is && window.fills => {
                let soon = Instant::now() + Duration::from_millis(50);
                self.left.get_or_insert((soon, w));
            }
            // It floats, and stays in view as it is until the camera moves.
            None if is && !was && !is_bare => (window.over, window.now) = (true, self.area),
            None if !is && was && window.over && self.desktop_view().is_some() => {
                self.leave_view();
                self.set_now(w, win::bounds(w));
                self.show(true);
            }
            _ => {}
        }
    }

    /// The user maximised a docked window, so it is all there is to see.
    fn fill(&mut self, w: WindowId, node: NodeId) {
        let from = self.desk.camera.at();
        (self.reveal, self.desk.resume) = (None, None);
        self.desk.used(w);
        self.desk.layout.bring(w);
        self.desk.filled = Some((node, from));
        if self.desk.layout.sole(from) != node {
            self.desk.camera.go(node);
        }
        if let Some(window) = self.desk.windows.get_mut(&w) {
            (window.now, window.can_fill) = (self.area, true);
            (window.fills, window.refused) = (true, 0);
        }
        self.leave_view();
        (self.claim, self.refocus) = (true, true);
        // Windows shows how it grows. What it covers stays until it does.
        self.grown = Some(Instant::now() + Duration::from_millis(300));
    }

    /// Move the camera from a window that has the screen to itself to the view that was there before.
    fn go_behind(&mut self, node: NodeId) {
        let from = self.desk.filled.map(|(_, from)| from);
        let has_row = self.desk.layout.tabs(node).len() > 1;
        // The row of tabs was there before, on the whole screen.
        if !has_row || from.is_none_or(|from| self.desk.layout.sole(from) != node) {
            self.desk.camera.leave(&self.desk.layout);
        }
    }

    /// The user made a window that had the screen to itself small again. Go back to the view that it
    /// has a place in.
    fn leave_full(&mut self, w: WindowId) {
        let node = self.desk.layout.node_of(w);
        let Some(node) = node.filter(|&id| self.desk.layout.window_of(id) == Some(w)) else {
            return;
        };
        let is_small = !win::is_maximised(w) && !win::is_minimised(w) && !self.is_video(w);
        let fills = self
            .desk
            .windows
            .get(&w)
            .is_some_and(|w| w.fills && !w.told);
        // Or the user has gone somewhere else since.
        let is_there = self.desk.layout.sole(self.desk.camera.at()) == node;
        if !is_small || !fills || !is_there || self.drag.is_some() {
            return;
        }
        self.go_behind(node);
        self.desk.filled = None;
        self.leave_view();
        self.set_now(w, win::bounds(w));
        (self.claim, self.refocus) = (true, true);
        self.show(false);
    }

    // The mouse on the backdrop

    /// The tab or picture at a point.
    pub fn hit(&self, point: (f64, f64)) -> Option<Part> {
        let tabs = self.scene().tabs(&self.desk.layout);
        if let Some((w, r)) = tabs.into_iter().find(|(_, r)| r.contains(point)) {
            let button = close_button(r, self.dpi);
            let is_button = button.is_some_and(|r| r.contains(point)) && !win::is_refused(w);
            return Some(if is_button {
                Part::Close(w)
            } else {
                Part::Tab(w)
            });
        }
        // Icons are drawn over the pictures.
        let mut from_top = self
            .piled(How::Icon)
            .rev()
            .chain(self.piled(How::Picture).rev());
        let found = from_top.find(|(_, r)| r.contains(point));
        found.map(|(w, _)| Part::Picture(w))
    }

    /// The windows that show in one of those ways, from the bottom up, and where.
    fn piled(&self, how: How) -> impl DoubleEndedIterator<Item = (WindowId, Rect)> {
        let shown = move |w: &WindowId| {
            let window = self.desk.windows.get(w).filter(|window| window.how == how);
            window.map(|window| (*w, window.now))
        };
        self.pile.iter().filter_map(shown)
    }

    pub fn gap_at(&self, point: (f64, f64)) -> Option<Gap> {
        let reach = GAP * self.dpi / 2.0 + 1.0;
        self.scene().gaps.into_iter().find(|g| {
            let l = g.line;
            let near = match g.axis {
                Axis::Row => Rect {
                    x: l.x - reach,
                    w: 2.0 * reach,
                    ..l
                },
                Axis::Column => Rect {
                    y: l.y - reach,
                    h: 2.0 * reach,
                    ..l
                },
            };
            near.contains(point)
        })
    }

    pub fn mouse_move(&mut self) {
        if self.motion.is_some() {
            return;
        }
        let point = win::cursor();
        if let Some(g) = &self.gap_drag {
            let by = match g.gap.axis {
                Axis::Row => point.0 - g.from.0,
                Axis::Column => point.1 - g.from.1,
            };
            self.desk.layout = g.before.clone();
            self.desk
                .layout
                .move_gap(g.gap.split, g.gap.index, by / g.gap.span);
            self.show(false);
            return;
        }
        if self.tab_drag.is_some() {
            self.slide_tab(point);
            return;
        }
        if let Some((part, from)) = self.pressed {
            if (point.0 - from.0).hypot(point.1 - from.1) > 8.0 * self.dpi {
                match part {
                    Part::Picture(w) => {
                        self.pressed = None;
                        if let Some(r) = self.desk.windows.get(&w).map(|w| w.now) {
                            self.start_picture_drag(w, from, r);
                        }
                    }
                    Part::Tab(w) => {
                        self.pressed = None;
                        self.start_tab_drag(w, from);
                    }
                    Part::Close(_) => {}
                }
            }
            return;
        }
        if self.drag.is_some() {
            return;
        }
        let hit = self.hit(point);
        let gap = if hit.is_none() {
            self.gap_at(point)
        } else {
            None
        };
        set_pointer(match (hit, gap.map(|g| g.axis)) {
            (Some(_), _) => IDC_HAND,
            (_, Some(Axis::Row)) => IDC_SIZEWE,
            (_, Some(Axis::Column)) => IDC_SIZENS,
            _ => IDC_ARROW,
        });
        self.set_hover(hit);
    }

    fn start_tab_drag(&mut self, w: WindowId, from: (f64, f64)) {
        let tabs = self.scene().tabs(&self.desk.layout);
        let Some((_, tab)) = tabs.into_iter().find(|(t, _)| *t == w) else {
            return;
        };
        self.unhover();
        self.tab_drag = Some(TabDrag {
            window: w,
            grip: from.0 - tab.x,
            before: self.desk.layout.clone(),
        });
        // So that Esc reaches the backdrop.
        self.focus_backdrop();
        self.slide_tab(win::cursor());
    }

    /// A tab follows the pointer along its row. Away from the row, its window comes out.
    fn slide_tab(&mut self, point: (f64, f64)) {
        let Some(t) = &self.tab_drag else { return };
        let (scene, w) = (self.scene(), t.window);
        let leaf = self.desk.layout.node_of(w);
        let strip = scene.strips.iter().find(|(id, _)| Some(*id) == leaf);
        let is_near = strip.is_some_and(|(_, r)| r.inset(-TEAR * self.dpi).contains(point));
        let slid = scene.slide(&self.desk.layout, w, point.0 - t.grip);
        if let Some((_, to)) = slid.filter(|_| is_near) {
            self.desk.layout = t.before.clone();
            self.desk.layout.move_tab(w, to);
            self.draw_marks(false);
            return;
        }
        self.desk.layout = self.tab_drag.take().expect("seen above").before;
        let Some(r) = self.desk.windows.get(&w).map(|w| w.now) else {
            return;
        };
        // Its window is as large as all of the place, which would hide the rest.
        let scale = (260.0 * self.dpi / r.w).min(1.0);
        let r = Rect {
            x: point.0 - r.w * scale / 2.0,
            y: point.1 - 12.0 * self.dpi,
            w: r.w * scale,
            h: r.h * scale,
        };
        self.start_picture_drag(w, point, r);
    }

    pub fn set_hover(&mut self, part: Option<Part>) {
        if self.hover != part && self.motion.is_none() {
            self.unhover();
            self.hover = part;
            self.name_at = part.map(|_| Instant::now() + HOVER);
            self.draw_marks(false);
        }
    }

    fn unhover(&mut self) {
        (self.hover, self.name_at) = (None, None);
        self.stage.show_name(None, self.dpi);
    }

    pub fn mouse_down(&mut self) {
        let point = win::cursor();
        self.name_at = None;
        self.stage.show_name(None, self.dpi);
        self.pressed = self.hit(point).map(|part| (part, point));
        self.was_on_part = self.pressed.is_some();
        if self.pressed.is_some() {
            self.stage.capture(true);
        }
        if self.pressed.is_none()
            && self.motion.is_none()
            && let Some(gap) = self.gap_at(point)
        {
            self.gap_drag = Some(GapDrag {
                gap,
                from: point,
                before: self.desk.layout.clone(),
            });
            self.stage.capture(true);
            self.focus_backdrop();
        }
    }

    /// Returns the window and where it came from when it goes back to another monitor.
    pub fn mouse_up(&mut self) -> Option<(WindowId, Came)> {
        let picture = self.held_picture();
        let was_gap = self.gap_drag.take().is_some();
        let tab = self.tab_drag.take();
        self.stage.capture(false);
        if let Some(t) = tab {
            self.select(t.window);
            return None;
        }
        let back = picture.and_then(|(w, _)| Some((w, self.end_drag(w)?)));
        if was_gap {
            self.refocus = true;
            self.settle();
        }
        if was_gap || picture.is_some() {
            return back;
        }
        let pressed = self.pressed.take().map(|(part, _)| part);
        match pressed.filter(|_| self.hit(win::cursor()) == pressed) {
            Some(Part::Tab(w)) => self.select(w),
            Some(Part::Close(w)) => win::close(w),
            Some(Part::Picture(w)) => {
                self.desk.used(w);
                let to = self
                    .desk
                    .layout
                    .node_of(w)
                    .unwrap_or(self.desk.layout.desktop());
                self.look(|c, _| c.go(to));
            }
            None => {}
        }
        None
    }

    /// A double click on nothing in particular shows the Desktop on its own.
    pub fn double_click(&mut self) {
        let point = win::cursor();
        // Two quick clicks on a row of tabs are two clicks.
        if let Some(Part::Tab(_) | Part::Close(_)) = self.hit(point) {
            self.mouse_down();
            return;
        }
        // The first click may have moved what was there out of the way.
        if !self.was_on_part && self.hit(point).is_none() && self.gap_at(point).is_none() {
            let desktop = self.desk.layout.desktop();
            self.look(|camera, _| camera.go(desktop));
        }
    }

    /// The middle button closes a tab.
    pub fn middle_down(&mut self) {
        self.middle = self.tab_at(win::cursor());
    }

    pub fn middle_up(&mut self) {
        let is_free = !self.is_grabbed() && !self.is_undecided();
        let pressed = self.middle.take().filter(|_| is_free);
        let pressed = pressed.filter(|&w| !win::is_refused(w));
        if let Some(w) = pressed.filter(|_| self.tab_at(win::cursor()) == pressed) {
            win::close(w);
        }
    }

    fn tab_at(&self, point: (f64, f64)) -> Option<WindowId> {
        match self.hit(point) {
            Some(Part::Tab(w) | Part::Close(w)) => Some(w),
            _ => None,
        }
    }

    /// Esc, or something else that took the mouse in the middle of a drag. Put things back.
    pub fn mouse_lost(&mut self) -> Option<(WindowId, Came)> {
        self.pressed = None;
        if let Some(g) = self.gap_drag.take() {
            self.desk.layout = g.before;
            self.refocus = true;
            self.show(false);
        }
        if let Some(t) = self.tab_drag.take() {
            self.desk.layout = t.before;
            self.refocus = true;
            self.show(false);
        }
        let d = self.drag.take_if(|d| d.grip.is_some())?;
        self.call_off(d)
    }

    /// End a drag as if it had never begun.
    pub fn call_off(&mut self, d: Drag) -> Option<(WindowId, Came)> {
        let came = d.came.map(|came| (d.window, came));
        if came.is_none() {
            self.restore_layout(d.before);
        } else {
            // It leaves, and what was shown for a drop here goes with it.
            (self.desk.layout, self.desk.camera) = d.before;
        }
        came
    }
}

impl Window {
    /// See whether it is maximised now.
    fn look(&mut self, w: WindowId) {
        let is = full(w);
        if let Some(was) = std::mem::replace(&mut self.full, is)
            && is.is_none()
        {
            self.lost = Some((win::tick(), was));
        }
    }

    /// Forget what depends on the monitor the window was on.
    fn fit_to(&mut self, w: WindowId, dpi: f64) {
        self.min = smallest(w, self.resizable, dpi);
        self.refused = 0;
        (self.icon, self.small) = (None, None);
    }

    /// It moves to another monitor, or the monitor changed. Where it is now is where it goes back.
    pub fn move_home(&mut self, w: WindowId, from: Rect, to: Rect) {
        if !self.ours {
            (self.place, self.home) = (Place::of(w), win::bounds(w));
            self.ours = true;
        }
        self.home = float_place(self.home, from, to).0;
    }

    /// Float it at its own size. One that was maximised is maximised there.
    fn go_home(&self, w: WindowId) {
        if self.place.maximised {
            self.place.moved_to(w, self.home).apply(w);
        } else {
            win::place(w, self.home, self.resizable);
        }
    }

    pub fn put_back(&self, w: WindowId) {
        if self.ours {
            rescue::let_go(w, self.place);
        }
    }
}

/// Whether the user can see it, as itself or as a picture.
fn is_seen(how: How) -> bool {
    matches!(how, How::Real | How::Picture | How::Icon)
}

/// The layout and camera with the dragged window dropped at `spot`.
fn with_drop(d: &Drag, spot: Option<Drop>) -> (Layout, Camera) {
    let (mut layout, mut camera) = d.rest.clone().expect("only a window that moved is dropped");
    if let Some(spot) = spot {
        drop_window(&mut layout, &mut camera, d.window, spot);
    }
    (layout, camera)
}

fn full(w: WindowId) -> Option<Place> {
    Some(Place::of(w)).filter(|place| place.maximised)
}

/// What is known about a window, with the title it has now. One that is closing may have none.
pub fn now_known(w: WindowId, window: &Window) -> Known {
    let mut known = window.known.clone();
    let title = win::title(w);
    if !title.is_empty() {
        known.app.title = title;
    }
    known.day = win::today();
    known
}

/// The smallest size a window is still usable at.
fn smallest(w: WindowId, resizable: bool, dpi: f64) -> (f64, f64) {
    if !resizable {
        let is = win::bounds(w);
        return (is.w, is.h);
    }
    let own = win::smallest(w);
    (own.0.max(USABLE.0 * dpi), own.1.max(USABLE.1 * dpi))
}

fn is_near(a: Rect, b: Rect) -> bool {
    let sides = [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h];
    sides.iter().all(|by| by.abs() <= 2.0)
}

/// Dialogs belong to a window, and are treated as part of it.
pub fn top_owner(mut w: WindowId) -> WindowId {
    while win::owner(w) != 0 {
        w = win::owner(w);
    }
    w
}

fn centred(r: Rect, w: f64, h: f64) -> Rect {
    let (cx, cy) = r.center();
    Rect {
        x: cx - w / 2.0,
        y: cy - h / 2.0,
        w,
        h,
    }
}

fn between(a: Rect, b: Rect, t: f64) -> Rect {
    let mix = |a: f64, b: f64| a + (b - a) * t;
    Rect {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        w: mix(a.w, b.w),
        h: mix(a.h, b.h),
    }
}
