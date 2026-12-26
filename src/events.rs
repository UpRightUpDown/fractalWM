//! What the user and Windows tell us, queued so that the manager handles one thing at a time.
//! Windows calls back in the middle of other calls, so the callbacks only ever push here.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use fractalwm::layout::{Side, WindowId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Everything,
    Out,
    In,
    Sideways(Side),
    Back,
    Forward,
    Focused,
    /// The tab after this one, or the one before it.
    Tab(bool),
    /// Go to a saved view, by its place in the list.
    View(usize),
    /// Ask for a name for what is in view.
    NameView,
    ForgetView(usize),
    FloatAll,
    Shortcuts,
    /// Start when the user signs in, or stop doing that.
    SignIn,
    /// Arrange the windows of programs that run as administrator too, or stop doing that.
    Administrator,
    /// Install the new version.
    Update,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Command(Command),
    /// The same, from the menu.
    Picked(Command),
    /// Alt and the mouse wheel. True zooms in.
    Wheel(bool),
    /// One of the `EVENT_` constants, about a window, and the tick at which it happened.
    Window(u32, WindowId, u32),
    MouseMove,
    MouseLeave,
    MouseDown,
    MouseUp,
    /// Another window took the mouse while a button was down, or we let go of it.
    MouseLost,
    DoubleClick,
    MiddleDown,
    MiddleUp,
    /// The user wants the menu of the icon by the clock.
    Menu,
    /// The user gave a view its name.
    Named,
    /// The helper for administrator windows came or went.
    Helper,
    /// Something changed about the next version.
    Update,
    ScreenChanged,
    /// Someone changed one of the `SPI_` settings.
    Setting(u32),
    /// Explorer restarted, so the tray icon is gone.
    TaskbarCreated,
}

thread_local! {
    static QUEUE: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
}

pub fn push(event: Event) {
    QUEUE.with_borrow_mut(|q| {
        // Windows reports every step of a move. Once is enough, because we look for ourselves.
        let is_again = match (q.back(), event) {
            (Some(Event::Window(kind, w, _)), Event::Window(k, v, _)) => (*kind, *w) == (k, v),
            (last, event) => last == Some(&event),
        };
        if !is_again {
            q.push_back(event);
        }
    });
}

pub fn is_empty() -> bool {
    QUEUE.with_borrow(VecDeque::is_empty)
}

pub fn next() -> Option<Event> {
    QUEUE.with_borrow_mut(VecDeque::pop_front)
}

static ENDED: AtomicBool = AtomicBool::new(false);

/// The user is signing out. Apps close one after another now, and that must not change the layout.
pub fn end() {
    ENDED.store(true, Ordering::Relaxed);
}

pub fn has_ended() -> bool {
    ENDED.load(Ordering::Relaxed)
}
