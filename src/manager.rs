//! Ties the monitors and the virtual desktops together, and keeps the layouts between runs.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use fractalwm::layout::{NodeId, Rect, WindowId};
use fractalwm::saved::{self, Board, Known};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ask;
use crate::events::{self, Command, Event};
use crate::keys;
use crate::reach::{self, Trouble};
use crate::rescue;
use crate::screen::{Came, Desk, Screen, Shared, is_forgotten, now_known, top_owner};
use crate::startup;
use crate::tray::{self, Tray, ViewItem};
use crate::update;
use crate::win::{self, Snapping};

/// How long after it opened a window can still get its place in a saved layout. Later on, a title
/// that happens to match must not pull away a window that is being used.
const FRESH: Duration = Duration::from_secs(30);
/// By then, an app has opened its other windows too, and they have their titles.
const SETTLED: Duration = Duration::from_secs(3);

pub struct Manager {
    /// One for each monitor. There is always at least one.
    screens: Vec<Screen>,
    shared: Rc<Shared>,
    desktops: win::Desktops,
    /// The virtual desktop in view. Empty while no window could tell.
    desktop: String,
    /// Saved layouts of virtual desktops that were not shown yet, and of monitors that are away.
    others: Vec<Board>,
    saved_layouts: String,
    /// How many times in a row that failed.
    unsaved: u32,
    /// The monitor that has the window that was used last.
    last: usize,
    /// How many saved views have a shortcut now.
    view_keys: usize,
    /// The monitor and the place there that the user is typing a name for.
    naming: Option<(String, String, NodeId)>,
    check_desktops: Option<Instant>,
    check_waiting: Option<Instant>,
    /// After a monitor came or went, Windows moves windows around for a while.
    check_windows: Option<Instant>,
    /// The icon by the clock is not there yet.
    check_tray: Option<Instant>,
    told_locked: bool,
    /// The user came to another virtual desktop, and it does not show yet.
    is_arriving: bool,
    /// The monitor that the menu was opened for.
    menu_on: Option<String>,
    /// What fractalWM last told Windows.
    snapping: Option<Snapping>,
    /// When it last took over a change that the user made to each part of that.
    took_snapping: (Option<Instant>, Option<Instant>),
}

impl Manager {
    pub fn new(owner: HWND) -> Self {
        let tray = Tray::new(owner);
        let check_tray = (!tray.add()).then(Instant::now);
        let shared = Rc::new(Shared::new(tray, win::snapping()));
        let monitors = win::monitors().into_iter();
        let mut others = rescue::stored_layouts();
        others.retain(|b| b.windows.values().any(|k| !is_forgotten(k)));
        let mut manager = Manager {
            screens: monitors.map(|m| Screen::new(m, shared.clone())).collect(),
            shared,
            desktops: win::Desktops::new(),
            desktop: String::new(),
            others,
            saved_layouts: String::new(),
            unsaved: 0,
            last: 0,
            view_keys: 0,
            naming: None,
            check_desktops: None,
            check_waiting: None,
            check_windows: None,
            check_tray,
            told_locked: false,
            is_arriving: false,
            menu_on: None,
            snapping: None,
            took_snapping: (None, None),
        };
        manager.desktop = manager.desktop_in_view().unwrap_or_default();
        for i in 0..manager.screens.len() {
            manager.screens[i].desk = manager.load(i, &manager.desktop.clone());
        }
        manager.add_all();
        manager.screens.iter().for_each(Screen::save_places);
        manager.hold_snapping();
        manager.welcome();
        manager
    }

    /// Whether the user has no layout yet.
    pub fn is_new(&self) -> bool {
        self.others.is_empty() && self.screens.iter().all(|s| s.desk.is_empty())
    }

    pub fn tray(&self) -> &Tray {
        &self.shared.tray
    }

    /// The monitors on which there is somewhere to zoom to. A game or a video gets the wheel itself.
    pub fn zoomable(&self) -> Vec<Rect> {
        let is_free = |s: &&Screen| s.is_active() && !s.is_watching();
        let active = self.screens.iter().filter(is_free);
        active.map(|s| s.all).collect()
    }

    /// Put every window back where it was.
    pub fn quit(&mut self) {
        self.call_off_drags();
        self.save_layouts();
        rescue::put_back(&self.shared.places(), self.shared.snapping.get());
        // The last chance, so it is worth a wait. The windows are back already.
        for _ in 0..60 {
            if self.unsaved == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            self.save_layouts();
        }
        self.screens.clear();
    }

    /// Windows' own snapping would grab a window that is dragged to the edge of the screen. Without
    /// it, though, Windows doesn't let the user drag a maximised window at all.
    fn hold_snapping(&mut self) {
        let on = self.shared.snapping.get().on && win::is_maximised(top_owner(win::foreground()));
        let now = Snapping {
            on,
            at_edges: false,
        };
        if self.snapping.replace(now) != Some(now) {
            win::set_snapping(now);
        }
    }

    /// The user changed Windows' snapping. That is how it has to be again when fractalWM ends.
    fn setting_changed(&mut self, what: u32) {
        if ![SPI_SETWINARRANGING, SPI_SETDOCKMOVING].contains(&what) {
            return;
        }
        let (now, mut theirs) = (win::snapping(), self.shared.snapping.get());
        let held = self.snapping.unwrap_or(now);
        // Both can change at once, with a message for each. After the first one fractalWM changes
        // both back, so that one takes over both, and the second one says nothing new.
        let take = |theirs: &mut bool, now, held, is_it, took: &mut Option<Instant>| {
            let is_done = took.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
            if now != held {
                (*theirs, *took) = (now, Some(Instant::now()));
            } else if is_it && !is_done {
                // The user turned off what fractalWM had turned off already.
                *theirs = now;
            }
        };
        let (on, at_edges) = &mut self.took_snapping;
        let is_on = what == SPI_SETWINARRANGING;
        take(&mut theirs.on, now.on, held.on, is_on, on);
        take(
            &mut theirs.at_edges,
            now.at_edges,
            held.at_edges,
            !is_on,
            at_edges,
        );
        self.shared.set_snapping(theirs);
        self.snapping = None;
        self.hold_snapping();
    }

    // Time

    /// Do what is due. Returns how long to sleep when nothing else happens. Zero means a frame of
    /// a motion was just shown and the next one should follow.
    pub fn tick(&mut self) -> Duration {
        let now = Instant::now();
        let due = |at: &mut Instant| *at <= now;
        if let Some(i) = self.cross() {
            self.screens[i].follow_drag();
        }
        self.hold_snapping();
        let is_dragging = self.dragging().is_some();
        let mut next: Vec<Instant> = Vec::new();
        for s in &mut self.screens {
            next.extend(s.tick(is_dragging));
        }
        if self.check_desktops.take_if(due).is_some() {
            self.look_at_desktops();
        }
        // While the user signs in, Explorer may be too busy for it.
        if self.check_tray.take_if(due).is_some() && !self.tray().add() {
            self.check_tray = Some(Instant::now() + Duration::from_secs(2));
        }
        let moving = self
            .screens
            .iter_mut()
            .filter_map(|s| s.step().then_some(()));
        let is_moving = moving.count() > 0;
        if is_moving {
            unsafe { DwmFlush() };
            self.screens.iter_mut().for_each(Screen::stepped);
            return Duration::ZERO;
        }
        let is_undecided = self.screens.iter().any(Screen::is_undecided);
        if !is_undecided {
            if self.check_windows.take_if(due).is_some() {
                self.add_all();
                self.welcome();
            }
            if self.check_waiting.take_if(due).is_some() {
                self.welcome();
            }
            if self.shared.is_changed.take() {
                rescue::keep_layouts(Some(self.layouts()));
            }
            if self.shared.save_at.get().is_some_and(|at| at <= now) {
                self.shared.save_at.set(None);
                self.save_layouts();
            }
            next.extend(self.check_windows);
            next.extend(self.check_waiting);
            next.extend(self.shared.save_at.get());
        }
        next.extend(self.check_desktops);
        next.extend(self.check_tray);
        let views = self.screens.iter().map(|s| s.desk.camera.views.len());
        let views = views.max().unwrap_or(0);
        if std::mem::replace(&mut self.view_keys, views) != views {
            keys::register_views(self.tray().owner(), views);
        }
        if is_dragging {
            return Duration::from_millis(10);
        }
        let next = next.into_iter().min();
        next.map_or(Duration::MAX, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }

    // Which monitor

    /// The one that has a window in its layout or floating on it.
    fn holding(&self, w: WindowId) -> Option<usize> {
        let has = |s: &Screen| s.desk.windows.contains_key(&w);
        self.screens.iter().position(has)
    }

    /// Whether it has a place on a virtual desktop that is not in view.
    fn is_docked_elsewhere(&self, w: WindowId) -> bool {
        let mut desks = self.screens.iter().flat_map(|s| s.desks.values());
        desks.any(|d| d.layout.node_of(w).is_some())
    }

    fn at(&self, point: (f64, f64)) -> Option<usize> {
        self.screens.iter().position(|s| s.all.contains(point))
    }

    /// The one that most of a window is on.
    fn under(&self, w: WindowId) -> Option<usize> {
        let b = win::bounds(w);
        let shared = |s: &Screen| {
            let w = b.right().min(s.all.right()) - b.x.max(s.all.x);
            let h = b.bottom().min(s.all.bottom()) - b.y.max(s.all.y);
            w.max(0.0) * h.max(0.0)
        };
        let all = self.screens.iter().map(shared).enumerate();
        let most = all.max_by(|a, b| a.1.total_cmp(&b.1));
        most.filter(|(_, part)| *part > 0.0).map(|(i, _)| i)
    }

    fn dragging(&self) -> Option<usize> {
        self.screens.iter().position(|s| s.drag.is_some())
    }

    /// The one that shortcuts are for: where the window in use is, or else where the pointer is.
    fn active(&self) -> usize {
        let now = top_owner(win::foreground());
        let owning = self.screens.iter().position(|s| s.stage.owns(now));
        // After a click on the icon by the clock, the pointer says nothing.
        let is_tray = win::is_taskbar(now) || now == self.tray().owner() as WindowId;
        let pointer = || self.at(win::cursor()).filter(|_| now != 0 && !is_tray);
        let i = self.holding(now).or(owning).or_else(pointer);
        i.unwrap_or(self.last).min(self.screens.len() - 1)
    }

    /// The one the mouse is for: where a button went down, or else where the pointer is.
    fn pointed(&mut self) -> &mut Screen {
        let grabbed = self.screens.iter().position(Screen::is_grabbed);
        let i = grabbed.or_else(|| self.at(win::cursor())).unwrap_or(0);
        &mut self.screens[i]
    }

    // Events

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Command(c) => self.command(self.active(), c),
            Event::Picked(c) => {
                let on = self.menu_on.take();
                let i = self
                    .screens
                    .iter()
                    .position(|s| Some(&s.name) == on.as_ref());
                self.command(i.unwrap_or_else(|| self.active()), c);
            }
            Event::Wheel(zoom_in) => {
                if self.dragging().is_none() {
                    self.pointed().wheel(zoom_in);
                }
            }
            Event::Window(kind, w, time) => self.window_event(kind, w, time),
            Event::ScreenChanged => self.monitors_changed(),
            Event::Setting(what) => self.setting_changed(what),
            Event::TaskbarCreated => {
                self.check_tray = Some(Instant::now());
                self.check_desktops = Some(Instant::now());
                self.screens.iter_mut().for_each(Screen::explorer_is_back);
            }
            Event::Menu => {
                let s = &self.screens[self.active()];
                let views = s.desk.camera.views.iter().enumerate();
                let views: Vec<_> = views
                    .map(|(i, v)| ViewItem {
                        name: v.name.clone(),
                        shows: s.desk.layout.shows(v.node),
                        key: keys::view_key(i),
                    })
                    .collect();
                self.menu_on = Some(s.name.clone());
                // The last notice would cover the menu. Windows can also show it for so long that
                // it is no longer true.
                self.tray().notice("", "");
                let picked = tray::menu(self.tray().owner(), &views, s.is_active());
                if let Some(command) = picked {
                    events::push(Event::Picked(command));
                }
                // Windows asks for permission in front only when the program that wants it is there.
                if picked != Some(Command::Administrator) {
                    let i = self.active();
                    self.screens[i].focus_in_view();
                }
            }
            Event::Helper => self.helper_changed(),
            Event::Update => {
                if let Some(version) = update::news() {
                    let text = "Click here for the menu, which now starts with the update. Your \
                                windows keep their places.";
                    self.tray()
                        .notice(&format!("fractalWM {version} is out"), text);
                }
                if update::has_failed() {
                    let text = "Nothing changed. Try it again later from the menu.";
                    self.tray().notice("fractalWM did not update", text);
                }
            }
            Event::Named => {
                let name = ask::answer().and_then(|name| saved::view_name(&name));
                let Some((name, (desktop, monitor, node))) = name.zip(self.naming.take()) else {
                    return;
                };
                let mut screens = self.screens.iter_mut();
                if let Some(s) = screens.find(|s| s.name == monitor)
                    && s.drag.is_none()
                    // The user can have gone to another virtual desktop before the answer.
                    && let Some(desk) = match desktop == self.desktop {
                        true => Some(&mut s.desk),
                        false => s.desks.get_mut(&desktop),
                    }
                    && desk.layout.has(node)
                {
                    desk.camera.save_view(&name, node);
                    self.shared.save_soon();
                }
            }
            Event::MouseMove => self.pointed().mouse_move(),
            Event::MouseLeave => {
                for s in self.screens.iter_mut().filter(|s| !s.is_undecided()) {
                    s.set_hover(None);
                }
            }
            Event::MouseDown => self.pointed().mouse_down(),
            Event::MouseUp => {
                self.cross();
                if let Some((w, came)) = self.pointed().mouse_up() {
                    self.send_back(w, came);
                }
            }
            Event::MouseLost => {
                let lost: Vec<_> = self.screens.iter_mut().map(Screen::mouse_lost).collect();
                for (w, came) in lost.into_iter().flatten() {
                    self.send_back(w, came);
                }
            }
            Event::DoubleClick => self.pointed().double_click(),
            Event::MiddleDown => self.pointed().middle_down(),
            Event::MiddleUp => self.pointed().middle_up(),
        }
    }

    /// Do what the user asked for on one of the monitors.
    fn command(&mut self, i: usize, command: Command) {
        let is_dragging = self.dragging().is_some();
        let s = &mut self.screens[i];
        match command {
            Command::FloatAll => {
                self.call_off_drags();
                self.screens.iter_mut().for_each(Screen::float_all);
            }
            Command::ForgetView(i) => {
                if i < s.desk.camera.views.len() && s.drag.is_none() {
                    s.desk.camera.views.remove(i);
                    self.shared.save_soon();
                }
            }
            Command::SignIn => {
                if let Err(e) = startup::turn(!startup::is_on()) {
                    let title = "\"Start when I sign in\" did not change";
                    self.tray().notice(title, &e.to_string());
                }
            }
            Command::Administrator => reach::turn(self.tray().owner(), !reach::is_on()),
            Command::Update => update::install(self.tray().owner()),
            _ if !s.is_active() || is_dragging => {}
            Command::NameView => {
                if ask::name(self.shared.tray.owner(), s.name_of_view()) {
                    let at = s.desk.camera.at();
                    self.naming = Some((self.desktop.clone(), s.name.clone(), at));
                }
            }
            command => self.screens[i].command(command),
        }
    }

    fn window_event(&mut self, kind: u32, w: WindowId, time: u32) {
        if self.screens.iter().any(|s| s.stage.owns(w)) {
            return;
        }
        match kind {
            EVENT_SYSTEM_FOREGROUND => {
                let w = top_owner(w);
                // Some apps show their window before it has a title, which hid it from us then.
                self.add(w);
                let Some(i) = self.holding(w) else { return };
                // Windows tells late. By now the user may be in another window.
                let now = top_owner(win::foreground());
                if now != 0 && now != w {
                    return;
                }
                self.last = i;
                self.screens.iter_mut().for_each(|s| s.reveal = None);
                let is_dragging = self.dragging().is_some();
                self.screens[i].activated(w, is_dragging);
            }
            EVENT_SYSTEM_MOVESIZESTART => self.start_drag(w, time),
            EVENT_SYSTEM_MOVESIZEEND => self.end_drag(w),
            EVENT_SYSTEM_MINIMIZESTART => {
                if let Some(i) = self.holding(w) {
                    self.screens[i].minimised(w);
                }
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                // One that was minimised from the start is new to us.
                self.add(w);
                if let Some(i) = self.holding(w) {
                    self.screens[i].unminimised(w);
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
            EVENT_OBJECT_LOCATIONCHANGE => {
                self.wandered(w);
                if let Some(i) = self.holding(w) {
                    self.screens[i].changed(w);
                }
            }
            EVENT_OBJECT_NAMECHANGE => {
                self.add(w);
                self.expect();
                if let Some(i) = self.holding(w) {
                    self.screens[i].renamed(w);
                } else if self.is_docked_elsewhere(w) {
                    self.shared.save_title();
                }
            }
            _ => {}
        }
    }

    // Windows

    fn add_all(&mut self) {
        for w in win::stack() {
            self.add(w);
            self.wandered(w);
        }
    }

    fn add(&mut self, w: WindowId) {
        self.fetch(w);
        // One that shows on every virtual desktop can still be past the edge of the screen, because
        // the Desktop was on its own on the one that the user left.
        let has = |s: &Screen| s.desks.values().any(|desk| desk.windows.contains_key(&w));
        let known = self.screens.iter().position(has);
        if self.holding(w).is_some()
            || !win::is_app_window_anywhere(w)
            || known.is_none() && !win::is_app_window(w)
            || win::is_locked(w)
            || self.desktops.is_current(w) == Some(false)
        {
            return;
        }
        if let Some(id) = self.desktops.id_of(w)
            && id != self.desktop
        {
            // The user is on the way to another virtual desktop. The window has a place there.
            self.check_desktops = Some(Instant::now() + Duration::from_millis(80));
            if !self.desktop.is_empty() || self.screens.iter().any(|s| s.desks.contains_key(&id)) {
                return;
            }
        }
        let Some(i) = self.under(w).or(known) else {
            return;
        };
        // It may have come here from another virtual desktop. One that shows on all of them has a
        // place on each.
        let is_everywhere = self.desktops.id_of(w).is_none();
        let mut desks = self.screens.iter_mut().flat_map(|s| s.desks.values_mut());
        match desks.find_map(|desk| desk.take_out(w, is_everywhere)) {
            Some(window) => {
                self.screens[i].adopt(w, window);
                self.screens.iter().for_each(Screen::save_places);
                // On arrival it may have a place here, and everything shows at once.
                if !self.is_arriving {
                    self.screens[i].show(true);
                }
            }
            None => self.screens[i].add(w),
        }
        self.expect();
    }

    /// An app can remember where fractalWM kept its window while the Desktop was on its own, and
    /// open there. Nobody would find it past the edge of the screen.
    fn fetch(&mut self, w: WindowId) {
        let is_ours = |s: &Screen| {
            let desks = s.desks.values().chain([&s.desk]);
            desks.into_iter().any(|desk| desk.windows.contains_key(&w))
        };
        let x = win::bounds(w).x;
        let is_there = self.screens.iter().any(|s| (s.past() - x).abs() < 40.0);
        if is_there && win::is_visible(w) && win::owner(w) == 0 && !self.screens.iter().any(is_ours)
        {
            self.screens[self.last.min(self.screens.len() - 1)].fetch(w);
            self.check_windows = Some(Instant::now() + Duration::from_millis(400));
        }
    }

    /// A window closed, or its app hid it, or it went to another virtual desktop.
    fn remove(&mut self, w: WindowId) {
        if let Some(i) = self.holding(w) {
            if let Some(came) = self.screens[i].remove(w)
                && let Some(s) = self.screens.iter_mut().find(|s| s.name == came.monitor)
            {
                s.restore_layout(came.before);
            }
            // Its place may wait again, and the next window of its app can be open already.
            self.expect();
            return;
        }
        let mut desks = self.screens.iter_mut().flat_map(|s| s.desks.values_mut());
        if let Some(window) = desks.find_map(|desk| desk.take_out(w, false)) {
            window.put_back(w);
            self.screens.iter().for_each(Screen::save_places);
            self.shared.save_soon();
        }
    }

    /// The helper for windows that run as administrator came, or it did not.
    fn helper_changed(&mut self) {
        if reach::is_leaving() {
            self.call_off_drags();
            // Only the helper can put them back, and it waits for this. It can have been gone.
            self.let_go_of_locked();
            self.finish();
            reach::leave();
            return;
        }
        if reach::is_there() {
            self.finish();
            self.add_all();
            self.welcome();
        }
        // What it was asked in the meantime did not happen.
        if reach::was_lost() {
            let screens = self.screens.iter_mut();
            screens
                .filter(|s| s.drag.is_none() && s.is_active())
                .for_each(|s| s.show(false));
        }
        // The menu left the keyboard to Windows' question.
        if win::foreground() == self.tray().owner() as WindowId {
            let i = self.active();
            self.screens[i].focus_in_view();
        }
        let (title, text) = match reach::trouble() {
            None => return,
            Some(Trouble::Old) => (
                "The helper needs an update",
                "Until then, administrator windows stay floating. Choose Dock administrator \
                 windows in the menu.",
            ),
            Some(Trouble::OtherUser) => (
                "Administrator windows stay floating",
                "This only works when your own Windows account is an administrator.",
            ),
            Some(Trouble::Failed) => (
                "The helper did not start",
                "Administrator windows stay floating. Choose Dock administrator windows in the \
                 menu to try again.",
            ),
            Some(Trouble::Stays) => (
                "The helper is still there",
                "Windows did not let it go. Choose Dock administrator windows in the menu to try \
                 again.",
            ),
        };
        self.tray().notice(title, text);
    }

    /// Put back the windows that had to wait for the helper.
    fn finish(&mut self) {
        rescue::finish();
        self.screens.iter().for_each(Screen::save_places);
    }

    /// Put the windows that run as administrator back where they were, and leave them alone.
    fn let_go_of_locked(&mut self) {
        let desks = self
            .screens
            .iter()
            .flat_map(|s| s.desks.values().chain([&s.desk]));
        let locked = desks.flat_map(|desk| desk.windows.keys());
        let locked: Vec<_> = locked.copied().filter(|&w| win::is_refused(w)).collect();
        for w in locked {
            self.remove(w);
        }
    }

    /// The user can move a floating window to another monitor without dragging it.
    fn wandered(&mut self, w: WindowId) {
        let (Some(i), Some(j)) = (self.holding(w), self.under(w)) else {
            return;
        };
        let s = &mut self.screens[i];
        let is_free = |s: &Screen| s.desk.windows.get(&w).is_some_and(|w| !w.ours);
        if i == j
            || !is_free(s)
            || s.desk.layout.node_of(w).is_some()
            || s.drag.as_ref().is_some_and(|d| d.window == w)
            || win::is_minimised(w)
        {
            return;
        }
        if let Some(window) = s.forget(w) {
            self.screens[j].adopt(w, window);
            self.screens[i].save_places();
        }
    }

    // Dragging

    fn start_drag(&mut self, w: WindowId, time: u32) {
        self.add(w);
        self.wandered(w);
        if let Some(i) = self.holding(w) {
            self.screens[i].start_drag(w, time);
        } else if !self.told_locked && win::is_visible(w) && win::is_locked(w) {
            self.told_locked = true;
            let text = "Windows does not let fractalWM move it. To change that, choose Dock \
                        administrator windows in the menu.";
            self.tray()
                .notice("This window runs as administrator", text);
        }
    }

    /// Hand a window that is dragged to the monitor the pointer is on. Returns the one that has it.
    fn cross(&mut self) -> Option<usize> {
        let Some(i) = self.dragging() else {
            self.shared.held.set(None);
            return None;
        };
        let d = self.screens[i].drag.as_ref()?;
        let is_moving = d.rest.is_some();
        self.shared
            .held
            .set((is_moving && d.grip.is_none()).then_some(d.window));
        let j = self.at(win::cursor()).filter(|_| is_moving).unwrap_or(i);
        if j != i {
            let from = self.screens[i].area;
            let (d, window) = self.screens[i].hand_over()?;
            // The other one has it before this one lets go, so its place is always in the file.
            self.screens[j].take_over(d, window, from);
            self.screens[i].show(true);
            self.screens[i].save_places();
            self.last = j;
        }
        Some(j)
    }

    fn end_drag(&mut self, w: WindowId) {
        if let Some(i) = self.dragging() {
            self.screens[i].catch_up(w);
        }
        let i = self.cross();
        self.shared.held.set(None);
        let Some(i) = i.filter(|&i| self.holding(w) == Some(i)) else {
            self.add(w);
            return;
        };
        if let Some(came) = self.screens[i].end_drag(w) {
            self.send_back(w, came);
        }
        self.wandered(w);
    }

    /// A window that was dragged to another monitor goes back to where the drag began.
    fn send_back(&mut self, w: WindowId, came: Came) {
        let Some(i) = self.holding(w) else { return };
        let Some(j) = self.screens.iter().position(|s| s.name == came.monitor) else {
            return;
        };
        if let Some(window) = self.screens[i].forget(w) {
            self.screens[j].take_back(w, window, came);
            self.screens[i].restore();
        }
    }

    fn call_off_drags(&mut self) {
        for i in 0..self.screens.len() {
            if let Some(d) = self.screens[i].drag.take()
                && let Some((w, came)) = self.screens[i].call_off(d)
            {
                self.send_back(w, came);
            }
        }
    }

    // Monitors

    fn monitors_changed(&mut self) {
        let now = win::monitors();
        // While the PC sleeps or is locked there may be none at all.
        if now.is_empty() {
            return;
        }
        let is_known = |s: &Screen| now.iter().any(|m| m.name == s.name);
        let is_new = |m: &&win::Monitor| !self.screens.iter().any(|s| s.name == m.name);
        let new: Vec<_> = now.iter().filter(is_new).cloned().collect();
        let gone: Vec<usize> = (0..self.screens.len())
            .filter(|&i| !is_known(&self.screens[i]))
            .collect();
        if !new.is_empty() || !gone.is_empty() {
            self.call_off_drags();
            self.save_layouts();
            self.check_windows = Some(Instant::now() + Duration::from_millis(400));
        }
        for i in gone.into_iter().rev() {
            let mut s = self.screens.remove(i);
            let desk = s.leave(Desk::new());
            s.desks.insert(self.desktop.clone(), desk);
            // Its layouts wait until it is back. Its windows float on the monitors that are left.
            for (desktop, desk) in &s.desks {
                let board = desk.board(desktop, &s.name);
                self.others.extend(board.to_find());
                desk.windows
                    .iter()
                    .for_each(|(&w, window)| window.put_back(w));
            }
            self.shared.save_places(&s.name, HashMap::new());
        }
        for s in &mut self.screens {
            if let Some(m) = now.iter().find(|m| m.name == s.name) {
                s.set_monitor(m);
            }
        }
        for m in new {
            self.screens.push(Screen::new(m, self.shared.clone()));
            let i = self.screens.len() - 1;
            self.screens[i].desk = self.load(i, &self.desktop.clone());
        }
        let order = |s: &Screen| now.iter().position(|m| m.name == s.name);
        self.screens.sort_by_key(order);
    }

    // Virtual desktops

    /// The virtual desktop the user is looking at. Only its windows can tell, so not when it has
    /// none.
    fn desktop_in_view(&self) -> Option<String> {
        let is_app =
            |w: &WindowId| win::is_visible(*w) && win::owner(*w) == 0 && !win::title(*w).is_empty();
        let mut all = win::stack().into_iter().filter(is_app);
        all.find_map(|w| {
            let id = self.desktops.id_of(w)?;
            (self.desktops.is_current(w) == Some(true)).then_some(id)
        })
    }

    fn look_at_desktops(&mut self) {
        // Cloaked on this desktop means that a Store app closed its window.
        let windows = self.screens.iter().flat_map(|s| s.desk.windows.keys());
        let windows: Vec<_> = windows.copied().collect();
        // One that Windows can't tell about stays where it is.
        let that = |is| {
            let known = |w: &WindowId| self.desktops.is_current(*w) == Some(is);
            windows.iter().copied().filter(known).collect::<Vec<_>>()
        };
        let (mut here, away) = (that(true), that(false));
        for w in here.iter().filter(|&&w| win::is_cloaked(w)) {
            self.remove(*w);
        }
        // A window that shows on every desktop doesn't make this one the desktop it was.
        here.retain(|&w| self.desktops.id_of(w).is_some());
        match self.desktop_in_view() {
            Some(id) if id != self.desktop => self.go_to_desktop(id),
            // Nothing is open only here, so nothing can say which desktop this is.
            None if here.is_empty() && !away.is_empty() => self.go_to_desktop(String::new()),
            // Moved to another desktop on their own.
            _ => away.into_iter().for_each(|w| self.remove(w)),
        }
    }

    /// Each virtual desktop has its own layouts. Windows on the one the user leaves stay as they are,
    /// because nobody can see them there.
    fn go_to_desktop(&mut self, to: String) {
        self.call_off_drags();
        let from = std::mem::replace(&mut self.desktop, to.clone());
        for i in 0..self.screens.len() {
            let known = self.screens[i].desks.remove(&to);
            // With windows of its own, it is surely another desktop than the one the user leaves.
            let is_other = known.as_ref().is_some_and(|desk| !desk.windows.is_empty());
            let next = known.unwrap_or_else(|| self.load(i, &to));
            let s = &mut self.screens[i];
            let mut old = s.leave(next);
            if from.is_empty() && !to.is_empty() {
                // This can be the same desktop as before, now that a window can say which one it is.
                // So its windows are here, and its layout too, if there is no other.
                if s.desk.is_empty() && !is_other {
                    std::mem::swap(&mut s.desk.layout, &mut old.layout);
                    std::mem::swap(&mut s.desk.camera, &mut old.camera);
                    std::mem::swap(&mut s.desk.waiting, &mut old.waiting);
                }
                for w in old.windows.keys().copied().collect::<Vec<_>>() {
                    let window = old.take_out(w, self.desktops.id_of(w).is_none());
                    s.desk.windows.extend(window.map(|window| (w, window)));
                }
            }
            s.desks.insert(from.clone(), old);
        }
        self.is_arriving = true;
        self.add_all();
        self.is_arriving = false;
        // The ones that show on every desktop.
        self.reunite(false);
        self.screens.iter_mut().for_each(Screen::arrive);
        self.expect();
    }

    // Layouts that come back

    /// The saved layout of a virtual desktop on one of the monitors, or an empty one.
    fn load(&mut self, i: usize, desktop: &str) -> Desk {
        let monitor = &self.screens[i].name;
        let is_it = |b: &Board| b.desktop == desktop && b.monitor == *monitor;
        let found = self.others.iter().position(is_it);
        found.map_or_else(Desk::new, |i| Desk::from_board(self.others.swap_remove(i)))
    }

    /// A window may be one that a saved layout waits for. Look when it has settled a bit.
    fn expect(&mut self) {
        let is_waiting = self.screens.iter().any(|s| !s.desk.waiting.is_empty());
        if is_waiting || self.desktop.is_empty() {
            // Some apps change their title all the time, so later ones don't put this off.
            let soon = Instant::now() + Duration::from_millis(150);
            let at = self.check_waiting.map_or(soon, |at| at.min(soon));
            self.check_waiting = Some(at);
        }
    }

    /// Give windows that are back their place in the saved layouts, also on another monitor than
    /// the one they are on.
    fn welcome(&mut self) {
        if self.desktop.is_empty()
            && let Some(id) = self.desktop_in_view()
        {
            self.go_to_desktop(id);
        }
        for i in self.reunite(true) {
            self.screens[i].welcomed();
        }
    }

    /// Put windows in the places that wait for them. Without `alike`, only the very same windows.
    /// Returns which monitors changed.
    fn reunite(&mut self, alike: bool) -> BTreeSet<usize> {
        let mut changed = BTreeSet::new();
        let mut placed = HashSet::new();
        let waiting = self.screens.iter().flat_map(|s| s.desk.waiting.iter());
        let waiting: HashMap<_, _> = waiting.map(|(&id, k)| (id, k.clone())).collect();
        if waiting.is_empty() {
            return changed;
        }
        let (mut open, mut fresh) = (Vec::new(), HashMap::new());
        for s in &self.screens {
            for (&w, window) in &s.desk.windows {
                if s.desk.layout.node_of(w).is_some() || self.desktops.is_current(w) == Some(false)
                {
                    continue;
                }
                let known = now_known(w, window);
                if let Some(at) = window.fresh.filter(|at| alike && at.elapsed() < FRESH) {
                    fresh.insert(w, at);
                }
                open.push(known);
            }
        }
        // A window that never closed is certainly the same, however long it has been open.
        let mut found = saved::same(&waiting, &open);
        // Another one is found by its looks, so nothing else that floats here may look like it. It
        // has to be new as well, because the user may have put the others where they are.
        for (id, w) in saved::pair(&waiting, &open) {
            if fresh.contains_key(&w) && !found.iter().any(|(i, o)| *i == id || *o == w) {
                found.push((id, w));
            }
        }
        let certain: HashSet<_> = found.iter().map(|(id, _)| *id).collect();
        self.find_alike(&fresh, &open, &mut found);
        // Two monitors can want the same window. The one that it is on gets it.
        let is_elsewhere = |&(id, w): &(WindowId, WindowId)| {
            let s = self.holding(w).map(|i| &self.screens[i]);
            !s.is_some_and(|s| s.desk.waiting.contains_key(&id))
        };
        found.sort_by_cached_key(is_elsewhere);
        for (id, w) in found {
            let has = |s: &Screen| s.desk.waiting.contains_key(&id);
            let (Some(i), Some(j)) = (self.holding(w), self.screens.iter().position(has)) else {
                continue;
            };
            if !placed.insert(w) {
                self.screens[j].desk.give_up(id);
                changed.insert(j);
                continue;
            }
            if i != j
                && let Some(mut window) = self.screens[i].forget(w)
            {
                window.move_home(w, self.screens[i].area, self.screens[j].area);
                self.screens[j].adopt(w, window);
                self.screens[i].save_places();
            }
            self.screens[j].welcome(id, w, !certain.contains(&id));
            self.last = j;
            changed.extend([i, j]);
        }
        changed
    }

    /// After a restart, an app can open its windows with other titles, or several that look the
    /// same. Those go to the places that its windows had.
    fn find_alike(
        &mut self,
        fresh: &HashMap<WindowId, Instant>,
        open: &[Known],
        found: &mut Vec<(WindowId, WindowId)>,
    ) {
        let returning = self.screens.iter().map(|s| &s.desk);
        let returning = returning.filter(|desk| desk.is_returning());
        let mut waits: Vec<_> = returning
            .flat_map(|desk| desk.waiting.iter())
            .filter(|(id, k)| !found.iter().any(|(i, _)| i == *id) && !win::is_still_open(k))
            .map(|(&id, k)| (id, k.clone()))
            .collect();
        // In the order of the layout, because these numbers count down.
        waits.sort_by_key(|(id, _)| -id);
        let is_free = |k: &&Known| {
            fresh.contains_key(&k.window) && !found.iter().any(|(_, w)| *w == k.window)
        };
        let mut opens: Vec<_> = open.iter().filter(is_free).cloned().collect();
        opens.sort_by_key(|k| (fresh[&k.window], k.window));
        let pairs = saved::alike(&waits, &opens);
        let newest = pairs.iter().map(|(_, w)| fresh[w]).max();
        match newest.map(|at| at + SETTLED) {
            Some(at) if at > Instant::now() => {
                self.check_waiting = Some(self.check_waiting.map_or(at, |old| old.min(at)));
            }
            _ => found.extend(pairs),
        }
    }

    /// All layouts, as text.
    fn layouts(&self) -> String {
        let mut boards = self.others.clone();
        for s in &self.screens {
            boards.push(s.desk.board(&self.desktop, &s.name));
            let desks = s.desks.iter();
            boards.extend(desks.map(|(desktop, desk)| desk.board(desktop, &s.name)));
        }
        boards.retain(|b| !b.windows.is_empty());
        boards.sort_by(|a, b| (&a.desktop, &a.monitor).cmp(&(&b.desktop, &b.monitor)));
        saved::write(&boards)
    }

    fn save_layouts(&mut self) {
        let text = self.layouts();
        if text == self.saved_layouts {
            self.unsaved = 0;
            rescue::keep_layouts(None);
        } else if rescue::store_layouts(&text).is_ok() {
            self.saved_layouts = text;
            self.unsaved = 0;
            rescue::keep_layouts(None);
        } else {
            self.unsaved += 1;
            self.shared.save_soon();
            if self.unsaved == 5 {
                self.shared.tell_unsaved();
            }
        }
    }
}
