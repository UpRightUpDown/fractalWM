//! Keeps the real windows, the backdrop and the layout in step.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use fractalwm::camera::Camera;
use fractalwm::layout::{Axis, Gap, Layout, NodeId, Rect, Tab, WindowId};
use fractalwm::saved::{self, Board, Known};
use fractalwm::scene::{
    Drop, Fit, GAP, Scene, drop_window, fit, float_home, float_place, keep_views,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ask;
use crate::events::{self, Command, Event};
use crate::keys;
use crate::rescue::{self, Place, Places};
use crate::stage::{Icon, Mark, Stage, set_pointer};
use crate::tray::{self, Tray, ViewItem};
use crate::win;

/// Below this a window is hard to work in, so it becomes a picture even if the app allows less.
/// Three columns on a laptop screen, 1280 wide after scaling, still fit.
const USABLE: (f64, f64) = (400.0, 240.0);
const MOTION: Duration = Duration::from_millis(240);
/// How long a dragged window stays over a new spot before the others make room.
const DWELL: Duration = Duration::from_millis(90);
/// Closing a window makes Windows activate another one. Within this time that is not the user.
const AFTER_CLOSE: Duration = Duration::from_millis(400);

/// How long after it opened a window can still get its place in a saved layout. Later on, a title
/// that happens to match must not pull away a window that is being used.
const FRESH: Duration = Duration::from_secs(30);
/// How many days a saved layout keeps the place of a window that does not come back.
const KEEP: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    /// The window itself, above the backdrop.
    Real,
    Picture,
    Icon,
    /// Out of view, below the backdrop.
    Covered,
    /// Out of view past the edge of the screen, because there is no backdrop to cover it.
    Away,
}

struct Window {
    /// Where it floats when the Desktop fills the screen.
    home: Rect,
    /// Where it goes when fractalWM lets go of it.
    place: Place,
    /// It is not where the user left it, so `home` and `place` say where that was. The user can
    /// move the others at any time, so for those both are read again before they are used.
    ours: bool,
    /// It floats over a view without the Desktop, because the user opened or put it there. It
    /// stays until the camera moves.
    over: bool,
    min: (f64, f64),
    resizable: bool,
    how: How,
    /// Where it is drawn right now, as itself or as a picture.
    now: Rect,
    icon: Option<Icon>,
    /// For its tab.
    small: Option<Icon>,
    /// The place it was last given.
    asked: Rect,
    /// How often in a row it did not take that place.
    refused: u8,
    known: Known,
    /// When it was first seen. None once the user has moved it.
    fresh: Option<Instant>,
}

struct Target {
    window: WindowId,
    to: Rect,
    how: How,
    /// Where the real window goes, and whether to resize it. None leaves it alone.
    real: Option<(Rect, bool)>,
    /// It is a tab behind another one.
    back: bool,
}

/// What the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    /// Of a window that is not in use, or its icon.
    Picture(WindowId),
    Tab(WindowId),
}

struct Motion {
    start: Instant,
    /// Window, from, to.
    moves: Vec<(WindowId, Rect, Rect)>,
}

struct Drag {
    window: WindowId,
    from: Rect,
    before: (Layout, Camera),
    /// The layout without the window, once it is clear that it is being moved.
    rest: Option<(Layout, Camera)>,
    was_maximised: bool,
    resizing: bool,
    spot: Option<Drop>,
    since: Instant,
    shown: Option<Drop>,
    /// When it is a picture that is dragged, where the pointer took hold of it.
    grip: Option<(f64, f64)>,
}

struct GapDrag {
    gap: Gap,
    from: (f64, f64),
    before: Layout,
}

pub struct Manager {
    layout: Layout,
    camera: Camera,
    area: Rect,
    dpi: f64,
    stage: Stage,
    windows: HashMap<WindowId, Window>,
    /// Saved windows that have a hidden place in the layout, until they open again.
    waiting: HashMap<WindowId, Known>,
    /// What the camera showed when the layout was saved, until the windows there are back.
    resume: Option<NodeId>,
    /// The virtual desktop the layout is for. Empty while no window could tell.
    desktop: String,
    /// Saved layouts for other desktops and monitors.
    others: Vec<Board>,
    saved_layouts: String,
    save_at: Option<Instant>,
    /// How many saved views have a shortcut now.
    view_keys: usize,
    /// What was in view when the user asked to save it, while they type a name.
    naming: Option<NodeId>,
    /// When to draw the tabs again, after a title changed.
    redraw: Option<Instant>,
    check_waiting: Option<Instant>,
    /// Most recently used first.
    recent: Vec<WindowId>,
    motion: Option<Motion>,
    drag: Option<Drag>,
    gap_drag: Option<GapDrag>,
    hover: Option<Part>,
    /// What was under the pointer when the button went down, and where that was.
    pressed: Option<(Part, (f64, f64))>,
    desktops: win::Desktops,
    /// The user is on another virtual desktop.
    suspended: bool,
    refocus: bool,
    reveal: Option<(Instant, WindowId)>,
    check_sizes: Option<Instant>,
    check_desktops: Option<Instant>,
    closed: Option<Instant>,
    restored: Option<(Instant, WindowId)>,
    wheel: Option<Instant>,
    told_locked: bool,
    told_unsaved: bool,
    snapping: bool,
    saved: Option<Places>,
    tray: Tray,
}

impl Manager {
    pub fn new(owner: HWND) -> Self {
        let layout = Layout::new();
        let (_, area) = win::screen();
        let snapping = win::snapping();
        let mut manager = Manager {
            camera: Camera::new(&layout),
            layout,
            area,
            dpi: win::dpi(),
            stage: Stage::new(area),
            windows: HashMap::new(),
            waiting: HashMap::new(),
            resume: None,
            desktop: String::new(),
            others: Vec::new(),
            saved_layouts: String::new(),
            save_at: None,
            view_keys: 0,
            naming: None,
            redraw: None,
            check_waiting: None,
            recent: Vec::new(),
            motion: None,
            drag: None,
            gap_drag: None,
            hover: None,
            pressed: None,
            desktops: win::Desktops::new(),
            suspended: false,
            refocus: false,
            reveal: None,
            check_sizes: None,
            check_desktops: None,
            closed: None,
            restored: None,
            wheel: None,
            told_locked: false,
            snapping,
            told_unsaved: false,
            saved: None,
            tray: Tray::new(owner),
        };
        for w in win::stack() {
            manager.add(w);
        }
        manager.save_places();
        // Windows' own snapping would grab a window that is dragged to the edge of the screen.
        win::set_snapping(false);
        manager.others = saved::read(&rescue::stored(rescue::LAYOUTS));
        manager.welcome();
        manager
    }

    pub fn tray(&self) -> &Tray {
        &self.tray
    }

    /// Whether anything is docked, so that the camera has somewhere to go.
    pub fn is_active(&self) -> bool {
        !self.suspended && self.layout.sole(self.layout.root()) != self.layout.desktop()
    }

    /// Put every window back where it was.
    pub fn quit(&mut self) {
        self.motion = None;
        self.gap_drag = None;
        if let Some(d) = self.drag.take() {
            (self.layout, self.camera) = d.before;
        }
        self.save_layouts();
        rescue::put_back(&self.places(), self.snapping);
        self.stage.hide();
    }

    // Time

    /// Do what is due. Returns how long to sleep when nothing else happens. Zero means a frame of
    /// a motion was just shown and the next one should follow.
    pub fn tick(&mut self) -> Duration {
        let now = Instant::now();
        let due = |at: Instant| at <= now;
        if self.drag.is_some() {
            self.follow_drag();
        }
        if self.drag.is_none()
            && let Some((_, w)) = self.reveal.take_if(|(at, _)| due(*at))
        {
            self.reveal(w);
        }
        if self.check_desktops.take_if(|at| due(*at)).is_some() {
            self.look_at_desktops();
        }
        if self.motion.is_some() {
            self.step();
            return Duration::ZERO;
        }
        // In the middle of a drag the layout is only a suggestion.
        if self.drag.is_none() && self.gap_drag.is_none() {
            if self.check_waiting.take_if(|at| due(*at)).is_some() {
                self.welcome();
            }
            if self.save_at.take_if(|at| due(*at)).is_some() {
                self.save_layouts();
            }
        }
        if self.redraw.take_if(|at| due(*at)).is_some() && self.stage.is_visible() {
            self.draw_marks(false);
        }
        if self.check_sizes.take_if(|at| due(*at)).is_some() {
            self.look_at_sizes();
        }
        if self.drag.is_some() {
            return Duration::from_millis(10);
        }
        [
            self.reveal.map(|(at, _)| at),
            self.redraw,
            self.check_sizes,
            self.check_desktops,
            self.check_waiting.filter(|_| self.gap_drag.is_none()),
            self.save_at.filter(|_| self.gap_drag.is_none()),
        ]
        .into_iter()
        .flatten()
        .min()
        .map_or(Duration::MAX, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }

    // Events

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Command(c) => self.command(c),
            Event::Wheel(zoom_in) => self.wheel(zoom_in),
            Event::Window(kind, w) => self.window_event(kind, w),
            Event::ScreenChanged => self.screen_changed(),
            Event::TaskbarCreated => {
                self.tray.add();
                self.stage.show_wallpaper();
            }
            Event::Menu => {
                let views = self.camera.views.iter().enumerate();
                let views: Vec<_> = views
                    .map(|(i, v)| ViewItem {
                        name: v.name.clone(),
                        shows: self.layout.shows(v.node),
                        key: keys::view_key(i),
                    })
                    .collect();
                tray::menu(self.tray.owner(), &views, self.is_active());
            }
            Event::Named => {
                let name = ask::answer().and_then(|name| saved::view_name(&name));
                let node = self.naming.filter(|&id| self.layout.has(id));
                if let (Some(name), Some(node), None) = (name, node, &self.drag) {
                    self.camera.save_view(&name, node);
                    self.views_changed();
                }
            }
            Event::MouseMove => self.mouse_move(),
            Event::MouseLeave => {
                if self.gap_drag.is_none() {
                    self.set_hover(None);
                }
            }
            Event::MouseDown => self.mouse_down(),
            Event::MouseUp => self.mouse_up(),
            Event::MouseLost => self.mouse_lost(),
            Event::DoubleClick => {
                if self.hit(win::cursor()).is_none() && self.gap_at(win::cursor()).is_none() {
                    let desktop = self.layout.desktop();
                    self.look(|camera, _| camera.go(desktop));
                }
            }
        }
    }

    fn window_event(&mut self, kind: u32, w: WindowId) {
        if self.stage.owns(w) {
            return;
        }
        match kind {
            EVENT_SYSTEM_FOREGROUND => self.activated(w),
            EVENT_SYSTEM_MOVESIZESTART => self.start_drag(w),
            EVENT_SYSTEM_MOVESIZEEND => self.end_drag(w),
            EVENT_SYSTEM_MINIMIZESTART => {
                if self.layout.node_of(w).is_some() {
                    self.closed = Some(Instant::now());
                    self.refocus = true;
                    if let Some(window) = self.windows.get_mut(&w) {
                        window.how = How::Covered;
                    }
                    self.change(|l| l.set_hidden(w, true));
                } else if let Some(window) = self.windows.get_mut(&w) {
                    window.how = How::Real;
                    self.closed = Some(Instant::now());
                    self.refocus = true;
                    if self.motion.is_none() && self.stage.is_visible() {
                        self.settle();
                    }
                }
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                if self.layout.node_of(w).is_some() {
                    self.set_now(w, win::bounds(w));
                    self.change(|l| l.set_hidden(w, false));
                } else {
                    self.restored(w);
                }
            }
            EVENT_OBJECT_SHOW => self.add(w),
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => self.remove(w),
            EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED => {
                if kind == EVENT_OBJECT_UNCLOAKED {
                    self.add(w);
                }
                // Switching desktops cloaks windows one by one. Look when that has settled.
                self.check_desktops = Some(Instant::now() + Duration::from_millis(80));
            }
            EVENT_OBJECT_LOCATIONCHANGE => self.maximised(w),
            EVENT_OBJECT_NAMECHANGE => self.renamed(w),
            _ => {}
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Shortcuts | Command::Quit => {}
            Command::FloatAll => {
                self.waiting.clear();
                self.change(|l| {
                    for w in l.windows() {
                        l.undock(w);
                    }
                });
            }
            Command::ForgetView(i) => {
                if i < self.camera.views.len() && self.drag.is_none() {
                    self.camera.views.remove(i);
                    self.views_changed();
                }
            }
            _ if !self.is_active() || self.drag.is_some() => {}
            Command::View(i) => {
                let view = self.camera.views.get(i).map(|v| v.node);
                if let Some(node) = view.filter(|&id| self.layout.shows(id)) {
                    self.look(|c, _| c.go(node));
                }
            }
            Command::NameView => {
                if ask::name(self.tray.owner(), self.name_of_view()) {
                    self.naming = Some(self.camera.at());
                }
            }
            Command::Everything => self.look(|c, l| c.toggle(l.root(), l)),
            Command::Out => self.look(|c, l| c.step_out(l)),
            Command::In => {
                let focused = self.focused_leaf();
                self.look(|c, l| {
                    if l.path(focused).contains(&c.at()) {
                        c.step_in(l, focused);
                    }
                });
            }
            Command::Sideways(side) => self.look(|c, l| c.sideways(l, side)),
            Command::Back => self.look(|c, l| c.back(l)),
            Command::Forward => self.look(|c, l| c.forward(l)),
            Command::Focused => {
                let focused = self.focused_leaf();
                self.look(|c, l| c.toggle(focused, l));
            }
            Command::Tab(next) => {
                let leaf = self.focused_leaf();
                let tabs = self.layout.tabs(leaf);
                let front = self.layout.window_of(leaf);
                if let Some(i) = tabs.iter().position(|&w| Some(w) == front) {
                    let by = if next { 1 } else { tabs.len() - 1 };
                    self.select(tabs[(i + by) % tabs.len()]);
                }
            }
        }
    }

    /// What to call what is in view, until the user types something better.
    fn name_of_view(&self) -> String {
        let at = self.layout.sole(self.camera.at());
        if at == self.layout.root() {
            return "Everything".into();
        }
        if at == self.layout.desktop() {
            return "Desktop".into();
        }
        let window = self.layout.window_of(at);
        window.map_or("Space".into(), win::title)
    }

    fn views_changed(&mut self) {
        let count = self.camera.views.len();
        if std::mem::replace(&mut self.view_keys, count) != count {
            keys::register_views(self.tray.owner(), count);
        }
        self.save_at = Some(Instant::now() + Duration::from_secs(1));
    }

    /// The leaf that has the window in use. Floating windows are all on the Desktop.
    fn focused_leaf(&self) -> NodeId {
        let from = Some(top_owner(win::foreground())).filter(|w| self.windows.contains_key(w));
        let w = from.or_else(|| self.recent.first().copied());
        w.and_then(|w| self.layout.node_of(w))
            .unwrap_or(self.layout.desktop())
    }

    fn wheel(&mut self, zoom_in: bool) {
        // One turn of a wheel sends several of these, and a trackpad sends a stream.
        let wait = Duration::from_millis(200);
        let is_early = self.wheel.is_some_and(|at| at.elapsed() < wait);
        if !self.is_active() || self.drag.is_some() || is_early {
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

    fn screen_changed(&mut self) {
        // Windows sends this for every kind of setting, most of which don't matter here.
        let (_, area) = win::screen();
        if (area, win::dpi()) == (self.area, self.dpi) {
            // It may be the change between light and dark.
            self.redraw = Some(Instant::now());
            return;
        }
        self.dpi = win::dpi();
        let before = std::mem::replace(&mut self.area, area);
        for (&w, window) in &mut self.windows {
            window.home = float_place(window.home, before, area).0;
            window.min = smallest(w, window.resizable, self.dpi);
            window.refused = 0;
            (window.icon, window.small) = (None, None);
        }
        self.motion = None;
        self.stage.set_area(area);
        self.show(false);
    }

    // Changes

    /// Move the camera, then show the result and give focus to something in view.
    fn look(&mut self, f: impl FnOnce(&mut Camera, &Layout)) {
        let before = self.camera.at();
        f(&mut self.camera, &self.layout);
        if self.camera.at() != before {
            self.resume = None;
            self.leave_view();
            self.refocus = true;
            self.show(true);
        }
    }

    /// What floats over a view stays behind when the camera moves on.
    fn leave_view(&mut self) {
        self.windows.values_mut().for_each(|w| w.over = false);
    }

    fn change(&mut self, f: impl Fn(&mut Layout)) {
        if self.gap_drag.take().is_some() {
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
        for (layout, camera) in copies.chain([(&mut self.layout, &mut self.camera)]) {
            let before = layout.clone();
            f(layout);
            camera.follow(&before, layout);
        }
        self.show(true);
    }

    fn add(&mut self, w: WindowId) {
        if self.windows.contains_key(&w) || !win::is_app_window(w) || win::is_locked(w) {
            return;
        }
        let (bounds, resizable) = (win::bounds(w), win::is_resizable(w));
        let window = Window {
            home: bounds,
            place: Place::of(w),
            ours: false,
            over: self.desktop_view().is_none(),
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
        };
        self.windows.insert(w, window);
        self.recent.push(w);
        self.expect();
    }

    /// Some windows get their title, or their final one, only after they open.
    fn renamed(&mut self, w: WindowId) {
        self.add(w);
        self.expect();
        if let Some(leaf) = self.layout.node_of(w) {
            if self.layout.tabs(leaf).len() > 1 {
                let soon = Instant::now() + Duration::from_millis(100);
                self.redraw.get_or_insert(soon);
            }
            // The title is in the saved layout. Some apps change it all the time.
            let soon = Instant::now() + Duration::from_secs(10);
            self.save_at.get_or_insert(soon);
        }
    }

    /// A window may be one that the saved layout waits for. Look when it has settled a bit.
    fn expect(&mut self) {
        if !self.waiting.is_empty() || self.desktop.is_empty() {
            self.check_waiting = Some(Instant::now() + Duration::from_millis(150));
        }
    }

    /// A floating window is no longer minimised.
    fn restored(&mut self, w: WindowId) {
        // One that was minimised from the start is new to us.
        self.add(w);
        let is_over = self.desktop_view().is_none() && win::foreground() == w;
        let Some(window) = self.windows.get_mut(&w) else {
            return;
        };
        window.now = win::bounds(w);
        window.over = is_over;
        if window.ours || self.stage.is_visible() {
            self.show(true);
        }
    }

    fn forget(&mut self, w: WindowId) -> Option<Window> {
        self.recent.retain(|&r| r != w);
        self.reveal.take_if(|(_, r)| *r == w);
        self.windows.remove(&w)
    }

    /// A window closed, or its app hid it, or it went to another virtual desktop.
    fn remove(&mut self, w: WindowId) {
        let Some(window) = self.forget(w) else {
            return;
        };
        if window.ours {
            // It may come back, and nothing else knows where it was.
            window.place.apply(w);
        }
        // Closed while it was being dragged. The others had made room for it.
        let dragged = self.drag.take_if(|d| d.window == w);
        let was_dragged = dragged.is_some();
        if let Some(d) = dragged {
            (self.layout, self.camera) = d.before;
            self.stage.capture(false);
        }
        self.closed = Some(Instant::now());
        self.refocus = true;
        if was_dragged || self.layout.node_of(w).is_some() {
            self.change(|l| {
                l.undock(w);
            });
        } else if self.motion.is_none() && self.stage.is_visible() {
            self.settle();
        }
        self.save_places();
    }

    fn set_now(&mut self, w: WindowId, now: Rect) {
        if let Some(window) = self.windows.get_mut(&w) {
            window.now = now;
        }
    }

    // Focus

    fn activated(&mut self, w: WindowId) {
        let w = top_owner(w);
        // Some apps show their window before it has a title, which hid it from us then.
        self.add(w);
        let Some(window) = self.windows.get(&w) else {
            return;
        };
        self.reveal = None;
        if window.how == How::Real {
            self.used(w);
        } else if self.drag.is_none() && !self.suspended {
            self.reveal = Some((Instant::now() + Duration::from_millis(120), w));
        }
    }

    fn used(&mut self, w: WindowId) {
        self.recent.retain(|&r| r != w);
        self.recent.insert(0, w);
    }

    /// The user went to a window that is not in use, with Alt+Tab or the taskbar. Show the largest
    /// view that it is usable in.
    fn reveal(&mut self, w: WindowId) {
        if self.closed.is_some_and(|at| at.elapsed() < AFTER_CLOSE) {
            self.focus_in_view();
            return;
        }
        self.used(w);
        let is_back = |node| self.layout.window_of(node) != Some(w);
        if self.layout.node_of(w).is_some_and(is_back) {
            self.select(w);
        }
        let to = match self.layout.node_of(w) {
            Some(node) => {
                let path = self.layout.path(node);
                // A tab that was in the back may be usable right here.
                let here = Some(self.camera.at()).filter(|at| path.contains(at));
                here.into_iter()
                    .chain(path)
                    .find(|&at| self.is_usable(node, at))
                    .unwrap_or(node)
            }
            None => self.layout.desktop(),
        };
        self.look(|c, _| c.go(to));
    }

    /// Bring a tab to the front of the ones it shares a place with.
    fn select(&mut self, w: WindowId) {
        self.used(w);
        self.layout.bring(w);
        self.refocus = true;
        self.show(true);
    }

    fn is_usable(&self, node: NodeId, at: NodeId) -> bool {
        let scene = Scene::new(&self.layout, at, self.area, self.dpi);
        let place = scene.place(node).map(|(_, r)| r);
        let window = self
            .layout
            .window_of(node)
            .and_then(|w| self.windows.get(&w));
        node == self.layout.sole(at)
            || place
                .zip(window)
                .is_some_and(|(r, w)| fit(r, w.min, self.dpi) == Fit::Real)
    }

    /// Keep the keyboard on something the user can see.
    fn focus_in_view(&mut self) {
        let real = |w: &WindowId| {
            let window = self.windows.get(w).filter(|_| !win::is_minimised(*w));
            window.is_some_and(|w| w.how == How::Real)
        };
        let is_over = |w: &WindowId| self.windows.get(w).is_some_and(|w| w.over);
        let alone = self.layout.window_of(self.layout.sole(self.camera.at()));
        let now = top_owner(win::foreground());
        let is_ours = self.windows.contains_key(&now) || self.stage.owns(now);
        let is_good = if is_ours {
            real(&now)
        } else {
            now != 0 && !win::is_shell(now)
        };
        if is_good && alone.is_none_or(|w| w == now || is_over(&now)) {
            return;
        }
        let next = alone.or_else(|| self.recent.iter().copied().find(real));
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
        // That also raises it above the windows in use.
        self.restack();
    }

    // Showing

    fn scene(&self) -> Scene {
        Scene::new(&self.layout, self.camera.at(), self.area, self.dpi)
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
        Some((d.window, self.windows.get(&d.window)?.now))
    }

    /// The Desktop on its own is the user's real desktop, so there is no backdrop.
    fn is_bare(&self) -> bool {
        self.layout.sole(self.camera.at()) == self.layout.desktop()
    }

    /// Where the Desktop is on the screen. None when the camera looks at something else.
    fn desktop_view(&self) -> Option<Rect> {
        if self.is_bare() {
            return Some(self.area);
        }
        let desktop = self.layout.desktop();
        let leaves = self.scene().leaves;
        let (_, r) = leaves.into_iter().find(|(id, _)| *id == desktop)?;
        r.intersects(&self.area).then_some(r)
    }

    fn targets(&self) -> Vec<Target> {
        let scene = self.scene();
        let place = |id| scene.place(id).map(|(_, r)| r);
        let pane = place(self.layout.desktop()).unwrap_or(self.area);
        let held = self.held();
        let mut out = Vec::new();
        for (&w, window) in &self.windows {
            if Some(w) == held || win::is_fullscreen(w) {
                continue;
            }
            let target = match self.layout.node_of(w) {
                Some(node) => match place(node) {
                    Some(r) if self.layout.tabs(node).contains(&w) => {
                        let mut target = self.docked(w, window, node, r);
                        // It gets its size as well, so that it is ready when its tab is picked.
                        target.back = self.layout.window_of(node) != Some(w);
                        if target.back && target.how != How::Away {
                            target.how = How::Covered;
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

    fn docked(&self, window: WindowId, w: &Window, node: NodeId, r: Rect) -> Target {
        if self.is_bare() {
            let past = Rect {
                x: self.area.right() + 4.0 * self.area.w,
                ..win::bounds(window)
            };
            return Target {
                window,
                to: r,
                how: How::Away,
                real: Some((past, false)),
                back: false,
            };
        }
        if !r.intersects(&self.area) {
            return Target {
                window,
                to: r,
                how: How::Covered,
                real: None,
                back: false,
            };
        }
        let fits = if node == self.layout.sole(self.camera.at()) {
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
                    real: None,
                    back: false,
                };
            }
        };
        // A window that can't be resized sits in the middle of its place.
        let to = if w.resizable {
            r
        } else {
            centred(r, w.min.0 * scale, w.min.1 * scale)
        };
        let (width, height) = (to.w / scale, to.h / scale);
        let real = self.on_screen(Rect {
            w: width,
            h: height,
            ..to
        });
        Target {
            window,
            to,
            how,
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
                real: None,
                back: false,
            };
        }
        if scale == 1.0 {
            let real = (!win::is_maximised(window)).then_some((to, w.resizable));
            return Target {
                window,
                to,
                how: How::Real,
                real,
                back: false,
            };
        }
        let how = if fit(to, (f64::MAX, f64::MAX), self.dpi) == Fit::Icon {
            How::Icon
        } else {
            How::Picture
        };
        let real = (how == How::Picture && !win::is_maximised(window))
            .then(|| (self.on_screen(w.home), w.resizable));
        Target {
            window,
            to,
            how,
            real,
            back: false,
        }
    }

    /// Apps don't draw what is off the screen, and that would show in their pictures.
    fn on_screen(&self, r: Rect) -> Rect {
        Rect {
            x: r.x.min(self.area.right() - r.w).max(self.area.x),
            y: r.y.min(self.area.bottom() - r.h).max(self.area.y),
            ..r
        }
    }

    fn show(&mut self, animate: bool) {
        if self.suspended {
            return;
        }
        self.let_go();
        let is_moved = self.windows.values().any(|w| w.how != How::Real);
        if !self.stage.is_visible() && self.is_bare() && !is_moved {
            self.save_places();
            return;
        }
        self.read_places();
        let targets = self.targets();
        for t in targets.iter().filter(|t| t.real.is_some()) {
            if let Some(w) = self.windows.get_mut(&t.window) {
                w.ours = true;
            }
        }
        for t in targets.iter().filter(|t| t.back) {
            if let Some(w) = self.windows.get_mut(&t.window)
                && !is_seen(w.how)
            {
                w.now = t.to;
            }
        }
        let is_moving = |t: &Target| !is_near(self.windows[&t.window].now, t.to);
        let animate = animate && targets.iter().any(is_moving);
        // Before anything moves, because fractalWM can be killed at any point after this.
        self.save_places();
        if animate {
            self.start_motion(&targets);
        }
        for t in &targets {
            if let Some((to, resize)) = t.real {
                let is_docked = self.layout.node_of(t.window).is_some();
                if is_docked && win::is_maximised(t.window) {
                    self.restored = Some((Instant::now(), t.window));
                    win::restore(t.window);
                }
                win::place(t.window, to, resize);
            }
            if let Some(w) = self.windows.get_mut(&t.window) {
                w.how = t.how;
                w.over &= self.layout.node_of(t.window).is_none();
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
        seen.retain(|t| !t.back || is_seen(self.windows[&t.window].how));
        seen.sort_by_key(|t| (!t.back, std::cmp::Reverse(depth(t.window))));
        let mut moves: Vec<_> = seen
            .iter()
            .map(|t| (t.window, self.windows[&t.window].now, t.to))
            .collect();
        moves.retain(|(_, from, to)| from.intersects(&self.area) || to.intersects(&self.area));
        let mut start: Vec<_> = moves.iter().map(|&(w, from, _)| (w, from)).collect();
        let held_picture = self.held_picture();
        start.extend(held_picture);
        self.hover = None;
        self.stage.show_pictures(&start);
        self.draw_marks(true);
        match self.held().filter(|_| held_picture.is_none()) {
            Some(held) => {
                self.stage.show_below(held);
                for (w, ..) in &moves {
                    win::stack_below(*w, self.stage.id(), self.stage.id());
                }
            }
            None => self.stage.show_below(HWND_TOPMOST as WindowId),
        }
        unsafe { DwmFlush() };
        self.motion = Some(Motion {
            start: Instant::now(),
            moves,
        });
    }

    fn step(&mut self) {
        let Some(motion) = &self.motion else { return };
        let t = (motion.start.elapsed().as_secs_f64() / MOTION.as_secs_f64()).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        for &(w, from, to) in &motion.moves {
            let r = between(from, to, eased);
            self.stage.move_picture(w, r);
            if let Some(window) = self.windows.get_mut(&w) {
                window.now = r;
            }
        }
        unsafe { DwmFlush() };
        if t >= 1.0 {
            self.motion = None;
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
            let mut pictures: Vec<_> = self
                .windows
                .iter()
                .filter(|(w, window)| window.how == How::Picture && Some(**w) != self.held())
                .map(|(&w, window)| (w, window.now))
                .collect();
            pictures.extend(self.held_picture());
            self.stage.show_pictures(&pictures);
            self.draw_marks(false);
        }
        self.check_sizes = Some(Instant::now() + Duration::from_millis(250));
        self.views_changed();
        if std::mem::take(&mut self.refocus) {
            self.focus_in_view();
        }
    }

    /// Put the backdrop below everything that is in use, and the rest below the backdrop. Only
    /// windows that go down are moved, because Windows may refuse to raise one.
    fn restack(&self) {
        let mut lowest = None;
        let mut sink = Vec::new();
        for w in win::stack() {
            let skip = self.stage.owns(w)
                || !win::is_visible(w)
                || win::is_minimised(w)
                || win::is_topmost(w)
                || win::is_shell(w)
                || win::is_cloaked(w);
            if skip {
                continue;
            }
            match self.windows.get(&top_owner(w)).map(|w| w.how) {
                Some(How::Picture | How::Icon | How::Covered) => sink.push(w),
                Some(How::Away) => {}
                _ => lowest = Some(w),
            }
        }
        let above = lowest.unwrap_or(HWND_NOTOPMOST as WindowId);
        if lowest.is_none() {
            self.stage.show_below(above);
        }
        // From the bottom up, each directly below the same window, so that they keep their order.
        for &w in sink.iter().rev() {
            win::stack_below(w, lowest.unwrap_or(self.stage.id()), self.stage.id());
        }
        if lowest.is_some() {
            self.stage.show_below(above);
        }
    }

    fn draw_marks(&mut self, moving: bool) {
        let scene = self.scene();
        let mut tabs = scene.tabs(&self.layout);
        tabs.retain(|(_, r)| r.intersects(&self.area));
        for (w, _) in &tabs {
            if let Some(window) = self.windows.get_mut(w)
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
        for &(w, place) in &tabs {
            let leaf = self.layout.node_of(w);
            if let Some(icon) = self.windows.get(&w).and_then(|w| w.small.as_ref()) {
                marks.push(Mark::Tab {
                    place,
                    icon,
                    title: win::title(w),
                    is_front: leaf.and_then(|id| self.layout.window_of(id)) == Some(w),
                    is_hovered: self.hover == Some(Part::Tab(w)),
                });
            }
        }
        if !moving {
            for window in self.windows.values().filter(|w| w.how == How::Icon) {
                if let Some(icon) = &window.icon {
                    marks.push(Mark::Icon(window.now, icon));
                }
            }
            if let Some(Part::Picture(w)) = self.hover
                && let Some(w) = self.windows.get(&w)
            {
                marks.push(Mark::Hover(w.now));
            }
        }
        let moved = self.drag.as_ref().filter(|d| d.rest.is_some());
        if let Some(d) = moved
            && let Some(node) = self.layout.node_of(d.window)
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
        for (&w, window) in &mut self.windows {
            let skip = window.how != How::Real
                || Some(w) == held
                || !window.resizable
                || self.layout.node_of(w).is_none()
                || win::is_maximised(w)
                || win::is_fullscreen(w);
            if skip {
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
        } else if self.windows.values().any(|w| w.refused == 2) {
            self.windows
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
        for (&w, window) in &mut self.windows {
            let is_sent_home = window.ours
                && window.asked == window.home
                && self.layout.node_of(w).is_none()
                && Some(w) != held
                && !win::is_minimised(w);
            if is_sent_home && (win::is_maximised(w) || is_near(win::bounds(w), window.home)) {
                window.ours = false;
            }
        }
    }

    /// See where the user left the windows that fractalWM has not moved.
    fn read_places(&mut self) {
        // A window that is being dragged was read when the drag began.
        let held = self.held();
        let mut away = Vec::new();
        for (&w, window) in &mut self.windows {
            if window.ours || Some(w) == held || win::is_minimised(w) {
                continue;
            }
            if win::is_visible(w) && !win::is_on_main(w) {
                away.push(w);
                continue;
            }
            window.home = win::bounds(w);
            window.asked = window.home;
            window.place = Place::of(w);
            if window.how == How::Real {
                window.now = window.home;
            }
        }
        // The other monitors are the user's own.
        for w in away {
            self.forget(w);
        }
    }

    /// Where to put back the windows that fractalWM has moved.
    fn places(&self) -> Places {
        let ours = self.windows.iter().filter(|(_, window)| window.ours);
        ours.map(|(&w, window)| (w, window.place)).collect()
    }

    fn save_places(&mut self) {
        let places = self.places();
        if self.saved.as_ref() == Some(&places) {
            return;
        }
        if rescue::save(&places, self.snapping).is_ok() {
            self.saved = Some(places);
        } else if !std::mem::replace(&mut self.told_unsaved, true) {
            self.tell_unsaved();
        }
    }

    fn tell_unsaved(&self) {
        let text = "If fractalWM is killed, your windows stay where they are at that moment. Your \
                    layout may not come back next time.";
        self.tray.notice("fractalWM can't save its files", text);
    }

    // Layouts that come back

    /// The virtual desktop the user is looking at. Only its windows can tell.
    fn desktop_id(&self) -> String {
        let mut here = self
            .windows
            .keys()
            .filter(|w| self.desktops.is_current(**w));
        here.find_map(|&w| self.desktops.id_of(w))
            .unwrap_or_default()
    }

    /// Take the saved layout of this desktop and monitor, if there is one.
    fn load_layout(&mut self) {
        self.desktop = self.desktop_id();
        let monitor = win::monitor();
        let is_ours = |b: &Board| (&b.desktop, &b.monitor) == (&self.desktop, &monitor);
        let found = self.others.iter().position(is_ours);
        if let Some(i) = found {
            let mut b = self.others.swap_remove(i);
            // A window was docked before Windows could tell which desktop this is.
            if !self.layout.windows().is_empty() {
                return;
            }
            let oldest = win::today().saturating_sub(KEEP);
            self.camera = Camera::new(&b.layout);
            self.camera.views = b.views;
            self.resume = Some(b.at).filter(|&at| at != b.layout.desktop());
            let before = b.layout.clone();
            b.windows
                .retain(|&w, k| k.day >= oldest || !b.layout.undock(w));
            self.camera.follow(&before, &b.layout);
            (self.layout, self.waiting) = (b.layout, b.windows);
            self.views_changed();
        }
    }

    /// Give windows that are back their place in the saved layout.
    fn welcome(&mut self) {
        if self.suspended {
            return;
        }
        if self.desktop.is_empty() {
            self.load_layout();
        }
        let is_new = |w: &WindowId, window: &Window| {
            window.fresh.is_some_and(|at| at.elapsed() < FRESH)
                && self.layout.node_of(*w).is_none()
                && self.desktops.is_current(*w)
        };
        let new = self.windows.iter().filter(|(w, window)| is_new(w, window));
        let open: Vec<_> = new.map(|(&w, window)| now_known(w, window)).collect();
        let found = saved::pair(&self.waiting, &open);
        if found.is_empty() {
            return;
        }
        for (id, window) in found {
            let hidden = win::is_minimised(window);
            self.layout.replace(id, Tab { window, hidden });
            self.waiting.remove(&id);
        }
        // Show what was in view then, unless the user went somewhere else since.
        if let Some(at) = self.resume.take_if(|at| self.layout.shows(*at)) {
            self.camera.widen(at);
        }
        self.refocus = true;
        self.show(true);
    }

    fn save_layouts(&mut self) {
        if events::has_ended() {
            return;
        }
        let windows = self.layout.windows().into_iter().filter_map(|w| {
            let open = self.windows.get(&w).map(|window| now_known(w, window));
            Some((w, open.or_else(|| self.waiting.get(&w).cloned())?))
        });
        let board = Board {
            desktop: self.desktop.clone(),
            monitor: win::monitor(),
            windows: windows.collect(),
            at: self.resume.unwrap_or(self.camera.at()),
            views: self.camera.views.clone(),
            layout: self.layout.clone(),
        };
        let mut boards = self.others.clone();
        boards.push(board);
        boards.retain(|b| !b.windows.is_empty());
        let text = saved::write(&boards);
        if text == self.saved_layouts {
            return;
        }
        if rescue::store(rescue::LAYOUTS, &text).is_ok() {
            self.saved_layouts = text;
        } else if !std::mem::replace(&mut self.told_unsaved, true) {
            self.tell_unsaved();
        }
    }

    // Dragging a window

    fn start_drag(&mut self, w: WindowId) {
        self.add(w);
        if !self.windows.contains_key(&w) {
            if !self.told_locked && win::is_visible(w) && win::is_locked(w) {
                self.told_locked = true;
                let text = "Windows does not let fractalWM move it, so it stays floating.";
                self.tray.notice("This window runs as administrator", text);
            }
            return;
        }
        if self.suspended {
            return;
        }
        if let Some(window) = self.windows.get_mut(&w) {
            window.fresh = None;
        }
        self.let_go();
        self.read_places();
        self.drag = Some(Drag {
            window: w,
            from: win::bounds(w),
            was_maximised: win::is_maximised(w),
            before: (self.layout.clone(), self.camera.clone()),
            rest: None,
            resizing: false,
            spot: None,
            since: Instant::now(),
            shown: None,
            grip: None,
        });
    }

    /// Pictures can be rearranged as well. The window itself stays behind the backdrop.
    fn start_picture_drag(&mut self, w: WindowId, grip: (f64, f64), from: Rect) {
        let Some(window) = self.windows.get_mut(&w) else {
            return;
        };
        window.how = How::Picture;
        window.now = from;
        self.drag = Some(Drag {
            window: w,
            from,
            was_maximised: false,
            before: (self.layout.clone(), self.camera.clone()),
            rest: None,
            resizing: false,
            spot: None,
            since: Instant::now(),
            shown: None,
            grip: Some(grip),
        });
        self.hover = None;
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

    fn follow_drag(&mut self) {
        let Some(is) = self.dragged_to() else { return };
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
            if let Some(window) = self.windows.get_mut(&d.window) {
                window.ours = true;
            }
            let was_docked = self.layout.node_of(d.window).is_some();
            if was_docked {
                (self.layout, self.camera) = d.rest.clone().expect("just set");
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
                (self.layout, self.camera) = with_drop(d, spot);
                // Until the drop, the window that is there stays in view below the new tab.
                if let (Some(Drop::Tab(node)), Some((rest, _))) = (spot, &d.rest)
                    && let Some(front) = rest.window_of(node)
                {
                    self.layout.bring(front);
                }
                self.show(true);
            }
        }
    }

    /// Where the dragged window would land now.
    fn spot(&self) -> Option<Drop> {
        let (layout, camera) = self.drag.as_ref()?.rest.as_ref()?;
        let scene = Scene::new(layout, camera.at(), self.area, self.dpi);
        scene.drop_at(layout, win::cursor())
    }

    fn end_drag(&mut self, w: WindowId) {
        let spot = self.spot();
        let is = match self.drag.as_ref().filter(|d| d.window == w) {
            Some(_) => self.dragged_to().unwrap_or(win::bounds(w)),
            None => win::bounds(w),
        };
        if self.drag.as_ref().is_some_and(|d| d.resizing) {
            self.resize(is);
        }
        let Some(mut d) = self.drag.take_if(|d| d.window == w) else {
            // It may have come from another monitor.
            self.add(w);
            return;
        };
        self.set_now(w, is);
        let Some(rest) = d.rest.take() else {
            if self.layout.node_of(w).is_some() {
                self.used(w);
                self.show(true);
            } else if is != d.from {
                self.moved(w, is);
                self.let_go();
                self.save_places();
            }
            return;
        };
        if !win::is_on_main(w) {
            // The other monitors are the user's own.
            (self.layout, self.camera) = rest;
            self.forget(w);
            self.show(true);
            return;
        }
        let was_docked = d.before.0.node_of(w).is_some();
        d.rest = Some(rest);
        // Esc puts the window back where the drag began.
        let cancelled = (is.x - d.from.x).abs() < 2.0 && (is.y - d.from.y).abs() < 2.0;
        let before = d.before.clone();
        (self.layout, self.camera) = match spot {
            _ if cancelled => d.before,
            None => d.before,
            Some(spot) => with_drop(&d, Some(spot)),
        };
        keep_views((&before.0, &before.1), &self.layout, &mut self.camera, w);
        // Over a view without the Desktop, a window that floats stays where it is let go.
        let is_free = self.is_bare() || self.desktop_view().is_none();
        let stays = spot.is_none() && !was_docked && is_free;
        if (spot == Some(Drop::Float) || stays) && !cancelled {
            let size = self.windows.get(&w).map(|w| (w.home.w, w.home.h));
            match size.filter(|_| d.grip.is_some()) {
                Some((width, height)) => {
                    self.moved(w, centred(is, width, height));
                    self.set_now(w, is);
                }
                None => self.moved(w, is),
            }
        }
        // It may have become a picture, and those don't take typing.
        self.refocus = true;
        self.used(w);
        // On the bare Desktop a window that floats before and after is none of our business.
        if was_docked || self.stage.is_visible() || self.layout.node_of(w).is_some() {
            self.show(true);
        } else {
            self.let_go();
            self.save_places();
        }
    }

    /// The user put a floating window somewhere.
    fn moved(&mut self, w: WindowId, to: Rect) {
        let view = self.desktop_view();
        let home = float_home(to, self.area, view.unwrap_or(self.area));
        let Some(window) = self.windows.get_mut(&w) else {
            return;
        };
        window.place = rescue::moved(window.place, window.home, home);
        window.home = home;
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
        if layout != self.layout {
            self.layout = layout;
            self.show(false);
        }
    }

    /// Maximising a docked window gives it the screen, and doing it again goes back.
    fn maximised(&mut self, w: WindowId) {
        let recently = |(at, r): (Instant, WindowId)| r == w && at.elapsed().as_millis() < 500;
        let Some(node) = self.layout.node_of(w) else {
            return;
        };
        if self.drag.is_some() || self.restored.is_some_and(recently) || !win::is_maximised(w) {
            return;
        }
        self.restored = Some((Instant::now(), w));
        self.used(w);
        win::restore(w);
        self.set_now(w, win::bounds(w));
        self.camera.toggle(node, &self.layout);
        self.leave_view();
        self.refocus = true;
        self.show(true);
    }

    // The mouse on the backdrop

    /// The tab or picture at a point.
    fn hit(&self, point: (f64, f64)) -> Option<Part> {
        let tabs = self.scene().tabs(&self.layout);
        if let Some((w, _)) = tabs.into_iter().find(|(_, r)| r.contains(point)) {
            return Some(Part::Tab(w));
        }
        self.windows
            .iter()
            .find(|(_, w)| matches!(w.how, How::Picture | How::Icon) && w.now.contains(point))
            .map(|(&w, _)| Part::Picture(w))
    }

    fn gap_at(&self, point: (f64, f64)) -> Option<Gap> {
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

    fn mouse_move(&mut self) {
        if self.motion.is_some() {
            return;
        }
        let point = win::cursor();
        if let Some(g) = &self.gap_drag {
            let by = match g.gap.axis {
                Axis::Row => point.0 - g.from.0,
                Axis::Column => point.1 - g.from.1,
            };
            self.layout = g.before.clone();
            self.layout
                .move_gap(g.gap.split, g.gap.index, by / g.gap.span);
            self.show(false);
            return;
        }
        if let Some((part, from)) = self.pressed {
            if (point.0 - from.0).hypot(point.1 - from.1) > 8.0 * self.dpi {
                self.pressed = None;
                let (Part::Picture(w) | Part::Tab(w)) = part;
                let Some(mut r) = self.windows.get(&w).map(|w| w.now) else {
                    return;
                };
                if let Part::Tab(_) = part {
                    // Its window is as large as all of the place, which would hide the rest.
                    let scale = (260.0 * self.dpi / r.w).min(1.0);
                    let (w, h) = (r.w * scale, r.h * scale);
                    let (x, y) = (from.0 - w / 2.0, from.1 - 12.0 * self.dpi);
                    r = Rect { x, y, w, h };
                }
                self.start_picture_drag(w, from, r);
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

    fn set_hover(&mut self, part: Option<Part>) {
        if self.hover != part && self.motion.is_none() {
            self.hover = part;
            self.draw_marks(false);
        }
    }

    fn mouse_down(&mut self) {
        let point = win::cursor();
        self.pressed = self.hit(point).map(|part| (part, point));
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
                before: self.layout.clone(),
            });
            self.stage.capture(true);
            self.focus_backdrop();
        }
    }

    fn mouse_up(&mut self) {
        let picture = self.held_picture();
        let was_gap = self.gap_drag.take().is_some();
        self.stage.capture(false);
        if let Some((w, _)) = picture {
            self.end_drag(w);
        }
        if was_gap {
            self.refocus = true;
            self.settle();
        }
        if was_gap || picture.is_some() {
            return;
        }
        let pressed = self.pressed.take().map(|(part, _)| part);
        match pressed.filter(|_| self.hit(win::cursor()) == pressed) {
            Some(Part::Tab(w)) => self.select(w),
            Some(Part::Picture(w)) => {
                self.used(w);
                let to = self.layout.node_of(w).unwrap_or(self.layout.desktop());
                self.look(|c, _| c.go(to));
            }
            None => {}
        }
    }

    /// Esc, or something else that took the mouse in the middle of a drag. Put things back.
    fn mouse_lost(&mut self) {
        self.pressed = None;
        if let Some(g) = self.gap_drag.take() {
            self.layout = g.before;
            self.refocus = true;
            self.show(false);
        }
        if let Some(d) = self.drag.take_if(|d| d.grip.is_some()) {
            (self.layout, self.camera) = d.before;
            self.refocus = true;
            self.show(true);
        }
    }

    // Virtual desktops

    /// The layout belongs to the virtual desktop it was made on. Step aside on the others.
    fn look_at_desktops(&mut self) {
        let mut docked = self.layout.windows();
        docked.retain(|w| self.windows.contains_key(w));
        let is_elsewhere = |w: &WindowId| !self.desktops.is_current(*w);
        let elsewhere: Vec<_> = docked.iter().copied().filter(is_elsewhere).collect();
        // Cloaked on this desktop means that a Store app closed its window.
        let gone: Vec<_> = self
            .windows
            .keys()
            .copied()
            .filter(|&w| win::is_cloaked(w) && self.desktops.is_current(w))
            .collect();
        for w in gone {
            self.remove(w);
        }
        if !docked.is_empty() && elsewhere.len() == docked.len() {
            if !self.suspended {
                self.suspended = true;
                self.motion = None;
                self.drag = None;
                self.stage.hide();
            }
            return;
        }
        if std::mem::take(&mut self.suspended) {
            self.refocus = true;
            self.show(false);
        }
        // Moved to another desktop on its own.
        for w in elsewhere {
            self.remove(w);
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

/// What is known about a window, with the title it has now.
fn now_known(w: WindowId, window: &Window) -> Known {
    let mut known = window.known.clone();
    known.app.title = win::title(w);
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
fn top_owner(mut w: WindowId) -> WindowId {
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
