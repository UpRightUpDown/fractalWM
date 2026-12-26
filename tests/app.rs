//! Runs the real program on a desktop of its own, with windows made here, so it never touches the
//! windows of whoever runs the tests. Nobody can point a mouse there, and Windows then reports the
//! pointer at the top left corner. That is why every drop here docks along the left edge.
#![cfg(windows)]

use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const EVERYTHING: usize = 0;
const FOCUSED: usize = 9;
const NEXT_TAB: usize = 10;
const FIRST_VIEW: usize = 100;
/// Its number in the menu of the icon by the clock.
const FLOAT_ALL: usize = 6;
const SIGN_IN: usize = 8;
const NAME_VIEW: usize = 3000;
const FORGET_FIRST_VIEW: usize = 2000;
const DESKTOP: &str = "fractalWM-test";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// left, top, right, bottom
type Edges = [i32; 4];

fn edges(r: RECT) -> Edges {
    [r.left, r.top, r.right, r.bottom]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Win(isize);

impl Win {
    fn h(self) -> HWND {
        self.0 as HWND
    }

    /// The part you can see.
    fn edges(self) -> Edges {
        unsafe {
            let mut r: RECT = zeroed();
            let what = DWMWA_EXTENDED_FRAME_BOUNDS as u32;
            let size = size_of::<RECT>() as u32;
            if DwmGetWindowAttribute(self.h(), what, (&raw mut r).cast(), size) < 0 {
                GetWindowRect(self.h(), &mut r);
            }
            edges(r)
        }
    }

    fn tell(self, event: u32) {
        unsafe { NotifyWinEvent(event, self.h(), OBJID_WINDOW, 0) };
        // Windows passes this on later than a message, so a shortcut right after it would be first.
        sleep(Duration::from_millis(100));
    }

    fn drag_to_the_left_edge(self) {
        self.hold_at_the_left_edge();
        self.tell(EVENT_SYSTEM_MOVESIZEEND);
    }

    fn hold_at_the_left_edge(self) {
        self.tell(EVENT_SYSTEM_MOVESIZESTART);
        self.move_to_the_left_edge();
    }

    fn move_to_the_left_edge(self) {
        // The last change may still be on its way.
        let mut still = (self.edges(), Instant::now());
        let start = Instant::now();
        while still.1.elapsed() < Duration::from_millis(400) {
            assert!(start.elapsed() < Duration::from_secs(8), "it keeps moving");
            sleep(Duration::from_millis(40));
            if self.edges() != still.0 {
                still = (self.edges(), Instant::now());
            }
        }
        // A little at a time, as a hand would.
        let [l, t, ..] = self.edges();
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        for step in 1..=8 {
            let (x, y) = (l - 12 * step, t + 9 * step);
            unsafe { SetWindowPos(self.h(), null_mut(), x, y, 0, 0, flags) };
            sleep(Duration::from_millis(40));
        }
        sleep(Duration::from_millis(400));
    }

    fn is_above(self, other: Win) -> bool {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
            unsafe { (*(out as *mut Vec<isize>)).push(w as isize) };
            1
        }
        let mut all: Vec<isize> = Vec::new();
        unsafe { EnumWindows(Some(each), (&raw mut all) as LPARAM) };
        let depth = |w: Win| all.iter().position(|&x| x == w.0).expect("window is open");
        depth(self) < depth(other)
    }
}

/// Where a window is when it is neither maximised nor minimised.
fn normal(w: Win) -> Edges {
    unsafe {
        let mut p: WINDOWPLACEMENT = zeroed();
        p.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(w.h(), &mut p);
        edges(p.rcNormalPosition)
    }
}

fn find(class: &str) -> Win {
    Win(unsafe { FindWindowW(wide(class).as_ptr(), null()) } as isize)
}

fn backdrop() -> Win {
    titled("fractalWM")
}

/// The window with the rows of tabs. It has the same class.
fn outlines() -> Win {
    titled("fractalWM outlines")
}

fn titled(title: &str) -> Win {
    let (class, title) = (wide("fractalWM.Backdrop"), wide(title));
    Win(unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) } as isize)
}

#[track_caller]
fn wait_until(what: &str, is_so: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "waited for: {what}"
        );
        sleep(Duration::from_millis(40));
    }
}

/// Windows that answer messages on a thread of their own, as an app's would.
fn open_windows(desktop: usize, places: Vec<Edges>) -> Vec<Win> {
    let titled = |(i, place)| (format!("Window {i}"), place);
    open(
        desktop,
        places.into_iter().enumerate().map(titled).collect(),
    )
}

fn open(desktop: usize, windows: Vec<(String, Edges)>) -> Vec<Win> {
    open_kind("fractalWM.Test", desktop, windows)
}

fn open_kind(class: &str, desktop: usize, windows: Vec<(String, Edges)>) -> Vec<Win> {
    let is_form = class == FORM;
    let class = wide(class);
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        SetThreadDesktop(desktop as _);
        let info = WNDCLASSW {
            lpfnWndProc: Some(if is_form { form } else { DefWindowProcW }),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&info);
        for (title, [l, t, r, b]) in windows {
            let title = wide(&title);
            let w = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                l,
                t,
                r - l,
                b - t,
                null_mut(),
                null_mut(),
                info.hInstance,
                null(),
            );
            send.send(Win(w as isize)).unwrap();
        }
        drop(send);
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    });
    let windows: Vec<Win> = receive.iter().collect();
    OPEN.lock().unwrap().extend(&windows);
    windows
}

/// A window like those of Windows Forms: when it is not maximised any more, it goes back to where
/// it was before by itself, wherever it was told to go. It needs a thread of its own.
const FORM: &str = "fractalWM.Form";

unsafe extern "system" fn form(w: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    thread_local!(static WAS: Cell<([i32; 4], bool)> = const { Cell::new(([0; 4], false)) });
    let done = unsafe { DefWindowProcW(w, message, a, b) };
    if message == WM_WINDOWPOSCHANGED {
        let (at, was_full) = WAS.get();
        let is_full = unsafe { IsZoomed(w) } != 0;
        let mut r: RECT = unsafe { zeroed() };
        unsafe { GetWindowRect(w, &mut r) };
        WAS.set((if is_full || was_full { at } else { edges(r) }, is_full));
        if was_full && !is_full {
            let ([l, t, r, b], flags) = (at, SWP_NOZORDER | SWP_NOACTIVATE);
            unsafe { SetWindowPos(w, null_mut(), l, t, r - l, b - t, flags) };
        }
    }
    done
}

/// Only one copy of fractalWM can run.
static ONE: Mutex<()> = Mutex::new(());
/// Every window a test opened, to close them before the next one.
static OPEN: Mutex<Vec<Win>> = Mutex::new(Vec::new());

/// A desktop to run on, and the work area there.
fn desktop() -> (MutexGuard<'static, ()>, usize, Edges) {
    let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    for w in OPEN.lock().unwrap().drain(..) {
        unsafe { PostMessageW(w.h(), WM_CLOSE, 0, 0) };
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let name = wide(DESKTOP);
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null(), "could not make a desktop to test on");
        assert!(SetThreadDesktop(desktop) != 0);
        let mut r: RECT = zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0);
        (one, desktop as usize, edges(r))
    }
}

/// Stands in for the key where Windows keeps what starts at sign-in, so that the real one is left
/// alone.
fn registry() -> String {
    format!("Software\\fractalWM-test-{}", std::process::id())
}

struct App {
    process: HANDLE,
    thread: HANDLE,
    folder: PathBuf,
}

impl App {
    fn start() -> App {
        App::start_with("")
    }

    /// Start it with something to pretend, as in `mod pretend` in `win.rs`.
    fn start_with(pretend: &str) -> App {
        let app = App::launch(pretend);
        let owner = || find("fractalWM.Owner");
        wait_until("fractalWM to start", || {
            app.assert_running();
            owner().0 != 0 && !windows_docks()[1]
        });
        // It answers once it handles what windows do.
        unsafe { SendMessageW(owner().h(), WM_NULL, 0, 0) };
        app
    }

    fn launch(pretend: &str) -> App {
        let folder = std::env::temp_dir().join(format!("fractalwm-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // The copy that watches for a kill inherits this too.
        unsafe { std::env::set_var("LOCALAPPDATA", &folder) };
        unsafe { std::env::set_var("FRACTALWM_PRETEND", folder.join("pretend.txt")) };
        unsafe { std::env::set_var("FRACTALWM_REGISTRY", registry()) };
        std::fs::write(folder.join("pretend.txt"), pretend).unwrap();
        let mut command = wide(&format!("\"{}\"", env!("CARGO_BIN_EXE_fractalwm")));
        let mut desktop = wide(DESKTOP);
        unsafe {
            let mut start: STARTUPINFOW = zeroed();
            start.cb = size_of::<STARTUPINFOW>() as u32;
            start.lpDesktop = desktop.as_mut_ptr();
            let mut made: PROCESS_INFORMATION = zeroed();
            let ok = CreateProcessW(
                null(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                0,
                null(),
                null(),
                &start,
                &mut made,
            );
            assert!(ok != 0, "could not start fractalWM");
            App {
                process: made.hProcess,
                thread: made.hThread,
                folder,
            }
        }
    }

    /// Start it once more, with the files it left.
    fn start_again(self) -> App {
        let pretend = std::fs::read_to_string(self.folder.join("pretend.txt")).unwrap();
        let app = App::start_with(&pretend);
        unsafe {
            CloseHandle(self.process);
            CloseHandle(self.thread);
        }
        std::mem::forget(self);
        app
    }

    /// Let something happen before fractalWM can look at it.
    fn hold_up(&self, meanwhile: impl Fn()) {
        assert_ne!(unsafe { SuspendThread(self.thread) }, u32::MAX);
        meanwhile();
        unsafe { ResumeThread(self.thread) };
    }

    fn file(&self) -> PathBuf {
        self.folder.join("fractalWM").join("windows.txt")
    }

    fn pretend(&self, what: &str) {
        std::fs::write(self.folder.join("pretend.txt"), what).unwrap();
    }

    fn layouts(&self) -> PathBuf {
        self.file().with_file_name("layouts.txt")
    }

    #[track_caller]
    fn assert_running(&self) {
        let state = unsafe { WaitForSingleObject(self.process, 0) };
        assert_eq!(
            state, WAIT_TIMEOUT,
            "fractalWM stopped. Is another copy running, or are you an administrator?"
        );
    }

    fn press(&self, shortcut: usize) {
        unsafe { PostMessageW(find("fractalWM.Owner").h(), WM_HOTKEY, shortcut, 0) };
    }

    fn pick(&self, item: usize) {
        unsafe { PostMessageW(find("fractalWM.Owner").h(), WM_COMMAND, item, 0) };
    }

    /// The Desktop on its own, which is the real desktop without a backdrop.
    fn show_the_desktop(&self) {
        unsafe { PostMessageW(backdrop().h(), WM_LBUTTONDBLCLK, 0, 0) };
        wait_until("the backdrop to go", || unsafe {
            IsWindowVisible(backdrop().h()) == 0
        });
    }

    fn quit(&self) {
        unsafe {
            PostMessageW(find("fractalWM.Owner").h(), WM_CLOSE, 0, 0);
            assert_eq!(WaitForSingleObject(self.process, 8000), WAIT_OBJECT_0);
        }
    }

    fn kill(&self) {
        unsafe {
            TerminateProcess(self.process, 1);
            WaitForSingleObject(self.process, 8000);
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.kill();
        // The other copy needs the file to put the windows and the Windows settings back.
        let start = Instant::now();
        while self.file().exists() && start.elapsed() < Duration::from_secs(8) {
            sleep(Duration::from_millis(40));
        }
        unsafe {
            CloseHandle(self.process);
            CloseHandle(self.thread);
        }
        let _ = std::fs::remove_dir_all(&self.folder);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&registry()).as_ptr()) };
    }
}

/// Whether Windows does its own snapping, and whether it does that at the edges of the screen.
fn windows_docks() -> [bool; 2] {
    [SPI_GETWINARRANGING, SPI_GETDOCKMOVING].map(|what| {
        let mut on = 0i32;
        unsafe { SystemParametersInfoW(what, 0, (&raw mut on).cast(), 0) };
        on != 0
    })
}

fn is_maximised(w: Win) -> bool {
    unsafe { IsZoomed(w.h()) != 0 }
}

fn is_near(a: Edges, b: Edges) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 3)
}

#[test]
fn docks_zooms_and_puts_everything_back() {
    let (_one, desktop, [left, top, right, bottom]) = desktop();
    let (width, middle) = (right - left, (left + right) / 2);
    let windows = open_windows(
        desktop,
        vec![
            [200, 150, 1000, 700],
            [300, 200, 1050, 720],
            [400, 100, 1000, 600],
        ],
    );
    let [a, b, c] = windows[..] else {
        panic!("three windows")
    };
    let all = || windows.iter().map(|w| w.edges()).collect::<Vec<_>>();
    let before = all();
    let is_back = || {
        all()
            .iter()
            .zip(&before)
            .all(|(is, was)| is_near(*is, *was))
    };

    let docks = windows_docks();

    // Without a place for its files a kill would leave windows scattered, so it does not start.
    let app = App::launch("");
    let folder = app.folder.clone();
    app.kill();
    drop(app);
    std::fs::create_dir_all(folder.join("fractalWM").join("windows.txt")).unwrap();
    let app = App::launch("");
    let message = || Win(unsafe { FindWindowW(null(), wide("fractalWM").as_ptr()) } as isize);
    wait_until("it to say why it doesn't start", || message().0 != 0);
    assert_eq!((find("fractalWM.Owner").0, windows_docks()), (0, docks));
    unsafe { PostMessageW(message().h(), WM_CLOSE, 0, 0) };
    assert_eq!(
        unsafe { WaitForSingleObject(app.process, 8000) },
        WAIT_OBJECT_0
    );
    std::fs::remove_dir(app.file()).unwrap();
    drop(app);

    // Starting moves nothing.
    let app = App::start();
    assert_eq!(all(), before);
    let off = [false, false];
    assert_eq!(windows_docks(), off, "Windows would grab what we drag");

    // The first window takes the left half, and the backdrop is below it.
    a.drag_to_the_left_edge();
    wait_until("the first window to dock", || {
        let [l, t, r, b] = a.edges();
        l - left < 30 && t - top < 30 && bottom - b < 30 && (r - middle).abs() < 30
    });
    wait_until("the backdrop", || a.is_above(backdrop()));

    // The second one makes it three columns.
    b.drag_to_the_left_edge();
    wait_until("the second window to dock", || {
        let [l, _, r, _] = b.edges();
        l - left < 30 && (r - left - width / 3).abs() < 30
    });
    wait_until("the first window to make room", || {
        (a.edges()[0] - left - width / 3).abs() < 30
    });

    // On its own, the window in use is maximised and the others are covered.
    let fills = |w: Win| is_maximised(w) && is_near(w.edges(), [left, top, right, bottom]);
    let column = b.edges();
    let in_columns = || {
        let is_small = [a, b, c].iter().all(|&w| !is_maximised(w));
        is_small && is_near(b.edges(), column) && a.is_above(backdrop())
    };
    app.press(FOCUSED);
    wait_until("one window to fill the screen", || fills(b));
    wait_until("the rest to be covered", || {
        b.is_above(backdrop()) && backdrop().is_above(a) && backdrop().is_above(c)
    });
    app.press(EVERYTHING);
    wait_until("everything to be back in view", in_columns);

    // A minimised window gives its space away, and gets it back.
    unsafe { ShowWindowAsync(b.h(), SW_MINIMIZE) };
    wait_until("the neighbour to take the space", || {
        a.edges()[0] - left < 30
    });
    unsafe { ShowWindowAsync(b.h(), SW_RESTORE) };
    wait_until("the neighbour to give it back", || {
        a.edges()[0] - left > 60 && b.edges()[0] - left < 30
    });

    // Maximising a docked window shows it on its own, and it stays maximised. Making it small again
    // goes back, whichever way it got there.
    let set = |w: Win, how| unsafe { ShowWindowAsync(w.h(), how) };
    for with_the_keys in [false, true] {
        wait_until("the columns", in_columns);
        sleep(Duration::from_millis(500));
        a.tell(EVENT_SYSTEM_FOREGROUND);
        if with_the_keys {
            app.press(FOCUSED);
        } else {
            set(a, SW_MAXIMIZE);
        }
        wait_until("the maximised window to be on its own", || {
            fills(a) && backdrop().is_above(b)
        });
        sleep(Duration::from_millis(700));
        assert!(fills(a), "it stays maximised");
        set(a, SW_RESTORE);
    }
    wait_until("the columns after that", in_columns);
    // It keeps that when it was minimised in between.
    sleep(Duration::from_millis(500));
    set(a, SW_MAXIMIZE);
    wait_until("it to be maximised again", || {
        fills(a) && backdrop().is_above(b)
    });
    sleep(Duration::from_millis(500));
    set(a, SW_MINIMIZE);
    wait_until("the others without it", || {
        b.is_above(backdrop()) && !is_maximised(b)
    });
    sleep(Duration::from_millis(500));
    set(a, SW_RESTORE);
    wait_until("it to be maximised as it was", || {
        fills(a) && backdrop().is_above(b)
    });

    // The user can change this meanwhile, and that has to last.
    let set_docks = |on: [bool; 2]| {
        for (what, on) in [SPI_SETWINARRANGING, SPI_SETDOCKMOVING].into_iter().zip(on) {
            unsafe { SystemParametersInfoW(what, on as u32, null_mut(), 0) };
        }
    };
    let set = |on: bool| unsafe {
        set_docks([on, on]);
        let owner = find("fractalWM.Owner").h();
        for what in [SPI_SETWINARRANGING, SPI_SETDOCKMOVING] {
            SendMessageW(owner, WM_SETTINGCHANGE, what as usize, 0);
        }
        sleep(Duration::from_millis(300));
    };
    set(false);
    app.quit();
    let after = windows_docks();
    set_docks(docks);
    assert_eq!(after, off);
    wait_until("every window to be back after quitting", is_back);
    assert!(!app.file().exists());
    drop(app);

    // A docked window is off the screen while the Desktop is on its own. An app that hides it and
    // shows it again gets it back where it was, and so does floating it from the menu.
    let app = App::start();
    a.drag_to_the_left_edge();
    wait_until("the first to dock for the desktop", || {
        a.edges()[0] - left < 30
    });
    app.show_the_desktop();
    wait_until("the docked window to be away", || a.edges()[0] > right);
    unsafe { ShowWindowAsync(a.h(), SW_HIDE) };
    wait_until("the hidden window to be back", || {
        is_near(a.edges(), before[0])
    });
    unsafe { ShowWindowAsync(a.h(), SW_SHOWNOACTIVATE) };
    sleep(Duration::from_millis(500));
    a.drag_to_the_left_edge();
    wait_until("it to dock once more", || a.edges()[0] - left < 30);
    app.show_the_desktop();
    wait_until("it to be away once more", || a.edges()[0] > right);
    app.pick(FLOAT_ALL);
    wait_until("every window to be back after floating", is_back);

    // Resizing a window that floats over one on its own leaves it there, also on the desktop.
    b.drag_to_the_left_edge();
    wait_until("the second to dock alone", || b.edges()[0] - left < 30);
    app.press(FOCUSED);
    wait_until("it to fill the screen", || {
        is_near(b.edges(), [left, top, right, bottom])
    });
    let over = open_windows(desktop, vec![[320, 160, 900, 640]])[0];
    sleep(Duration::from_millis(300));
    over.tell(EVENT_SYSTEM_MOVESIZESTART);
    sleep(Duration::from_millis(300));
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(over.h(), null_mut(), 0, 0, 640, 520, flags) };
    sleep(Duration::from_millis(300));
    over.tell(EVENT_SYSTEM_MOVESIZEEND);
    let put = over.edges();
    app.press(EVERYTHING);
    wait_until("the docked window to make room", || {
        b.edges()[2] < right - 30
    });
    app.show_the_desktop();
    wait_until("the resized window to be where it was put", || {
        is_near(over.edges(), put)
    });
    unsafe { PostMessageW(over.h(), WM_CLOSE, 0, 0) };
    app.quit();
    wait_until("every window to be back again", is_back);
    drop(app);

    // Killed halfway, the other copy puts everything back.
    let app = App::start();
    a.drag_to_the_left_edge();
    wait_until("the first to dock again", || a.edges()[0] - left < 30);
    c.drag_to_the_left_edge();
    wait_until("both to dock", || {
        c.edges()[0] - left < 30 && a.edges()[2] > a.edges()[0] && !is_back()
    });
    set(false);
    set(true);
    let held = windows_docks();
    app.kill();
    wait_until("every window to be back after a kill", is_back);
    wait_until("the file to be gone", || !app.file().exists());
    let after = windows_docks();
    set_docks(docks);
    assert_eq!((held, after), (off, [true, true]));

    // A window that closes gives its space to the others, even in the middle of a drag.
    drop(app);
    let app = App::start();
    a.drag_to_the_left_edge();
    b.drag_to_the_left_edge();
    wait_until("both to dock again", || a.edges()[0] - left > 60);
    c.hold_at_the_left_edge();
    wait_until("both to make room", || b.edges()[0] - left > 60);
    unsafe { PostMessageW(c.h(), WM_CLOSE, 0, 0) };
    wait_until("the room to close again", || b.edges()[0] - left < 30);
    unsafe { PostMessageW(b.h(), WM_CLOSE, 0, 0) };
    wait_until("the neighbour to take the space", || {
        a.edges()[0] - left < 30
    });
    app.assert_running();
    app.quit();
}

#[test]
fn layouts_come_back() {
    let (_one, desktop, [left, _, right, _]) = desktop();
    let windows = open_windows(desktop, vec![[200, 150, 1000, 700], [300, 200, 1050, 720]]);
    let [a, b] = windows[..] else {
        panic!("two windows")
    };
    let before = [a.edges(), b.edges()];
    let is_first = |w: Win| w.edges()[0] - left < 30;
    let is_second = |w: Win| w.edges()[0] - left > 60 && w.edges()[1] < 30;

    let app = App::start();
    a.drag_to_the_left_edge();
    // fractalWM can be so late that the drag is over when it first looks where the window is.
    wait_until("the first to dock", || is_first(a));
    sleep(Duration::from_millis(500));
    b.tell(EVENT_SYSTEM_MOVESIZESTART);
    app.hold_up(|| {
        b.move_to_the_left_edge();
        b.tell(EVENT_SYSTEM_MOVESIZEEND);
    });
    wait_until("both to dock", || is_first(b) && is_second(a));
    app.quit();
    wait_until("both to be back", || {
        is_near(a.edges(), before[0]) && is_near(b.edges(), before[1])
    });

    // The same windows, so there is no doubt.
    let app = app.start_again();
    wait_until("the layout to be back", || is_first(b) && is_second(a));
    app.quit();

    // One of them closed. When it opens again it gets its place, and other windows don't.
    unsafe { PostMessageW(b.h(), WM_CLOSE, 0, 0) };
    let app = app.start_again();
    wait_until("the one that is left", || is_first(a));
    // Its app was closed while the Desktop was on its own, and opens it where it was then.
    let screen =
        [SM_XVIRTUALSCREEN, SM_CXVIRTUALSCREEN].map(|what| unsafe { GetSystemMetrics(what) });
    let x = screen[0] + screen[1] + 4 * (right - left);
    let lost = vec![("Lost".into(), [x, 220, x + 650, 700])];
    let lost = open_kind("fractalWM.Other", desktop, lost)[0];
    wait_until("it to be brought back", || {
        let [l, _, r, _] = lost.edges();
        l > left && r < right
    });
    let place = [350, 220, 1000, 700];
    let other = open_kind("fractalWM.Other", desktop, vec![("Window 1".into(), place)])[0];
    let floats = other.edges();
    // By then a window with another title would have it.
    sleep(Duration::from_millis(4500));
    assert!(is_near(other.edges(), floats) && is_first(a));
    // Two that look like it. The user moves both, so both stay where they are.
    let twins = std::cell::OnceCell::new();
    app.hold_up(|| {
        let _ = twins.set(open(desktop, vec![("Window 1".into(), place); 2]));
    });
    let twins = twins.into_inner().unwrap();
    sleep(Duration::from_millis(600));
    let events = [
        EVENT_SYSTEM_MOVESIZESTART,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_OBJECT_NAMECHANGE,
    ];
    for event in events {
        twins.iter().for_each(|w| w.tell(event));
    }
    sleep(Duration::from_millis(4500));
    assert!(is_first(a) && twins.iter().all(|w| is_near(w.edges(), floats)));
    for w in twins {
        unsafe { PostMessageW(w.h(), WM_CLOSE, 0, 0) };
    }
    sleep(Duration::from_millis(500));
    // One opens with another title, and one more a moment later with the old one. That one is
    // certain, and the first one floats.
    let changed = open(desktop, vec![("Untitled".into(), place)])[0];
    sleep(Duration::from_millis(500));
    let b = open(desktop, vec![("Window 1".into(), place)])[0];
    wait_until("the second to be back", || is_first(b) && is_second(a));
    sleep(Duration::from_millis(4500));
    assert!(is_near(changed.edges(), floats) && is_first(b));
    unsafe { PostMessageW(changed.h(), WM_CLOSE, 0, 0) };
    // On its own it gets the place.
    app.quit();
    unsafe { PostMessageW(b.h(), WM_CLOSE, 0, 0) };
    let app = app.start_again();
    wait_until("the one that is left once more", || is_first(a));
    // Its app opens with another window first, which gets the place, and leaves it behind.
    let first = open(desktop, vec![("Sign in".into(), place)])[0];
    wait_until("the first one to have the place", || {
        is_first(first) && is_second(a)
    });
    unsafe { PostMessageW(first.h(), WM_CLOSE, 0, 0) };
    wait_until("the one that is left, after the first", || is_first(a));
    let second = open(desktop, vec![("Welcome".into(), place)])[0];
    wait_until("the second one to have the place", || {
        is_first(second) && is_second(a)
    });
    // This time the real one is open already when the other closes.
    let b = open(desktop, vec![("Untitled".into(), place)])[0];
    sleep(Duration::from_millis(500));
    assert!(is_near(b.edges(), floats) && is_first(second));
    unsafe { PostMessageW(second.h(), WM_CLOSE, 0, 0) };
    wait_until("it to have the place with another title", || {
        is_first(b) && is_second(a)
    });
    let title = wide("Window 1");
    unsafe { SendMessageW(b.h(), WM_SETTEXT, 0, title.as_ptr() as isize) };
    sleep(Duration::from_millis(500));

    // One that has its own place does not stand in the way of another that looks like it.
    let twin = || open(desktop, vec![("Window 0".into(), place)])[0];
    let docked = twin();
    docked.drag_to_the_left_edge();
    wait_until("the twin to dock", || is_first(docked) && is_second(b));
    app.quit();
    wait_until("the twin to be back", || is_near(docked.edges(), floats));
    unsafe { PostMessageW(docked.h(), WM_CLOSE, 0, 0) };
    let app = app.start_again();
    wait_until("the two that are left", || is_first(b) && is_second(a));
    let docked = twin();
    wait_until("the twin to get its place", || {
        is_first(docked) && is_second(b)
    });
    unsafe { PostMessageW(docked.h(), WM_CLOSE, 0, 0) };
    wait_until("its space to be gone", || is_first(b) && is_second(a));

    // Signing out closes every app, and the layout must not follow that. It has the last titles.
    sleep(Duration::from_millis(1500));
    unsafe {
        SendMessageW(
            b.h(),
            WM_SETTEXT,
            0,
            wide("Window 1, saved").as_ptr() as isize,
        )
    };
    sleep(Duration::from_millis(500));
    unsafe { SendMessageW(find("fractalWM.Owner").h(), WM_ENDSESSION, 1, 0) };
    wait_until("both to be back for signing out", || {
        is_near(a.edges(), before[0]) && is_near(b.edges(), floats)
    });
    unsafe { PostMessageW(b.h(), WM_CLOSE, 0, 0) };
    sleep(Duration::from_millis(1500));
    app.kill();
    let saved = std::fs::read_to_string(app.layouts()).unwrap();
    assert!(saved.contains("Window 0") && saved.contains("Window 1, saved"));

    // Another program wrote nonsense.
    let nonsense = saved.replace("\t", "\t9");
    std::fs::write(app.layouts(), &nonsense).unwrap();
    let app = app.start_again();
    sleep(Duration::from_millis(500));
    app.assert_running();
    assert!(is_near(a.edges(), before[0]));
    app.quit();
    let aside = std::fs::read_to_string(app.layouts().with_extension("old"));
    assert_eq!(aside.unwrap(), nonsense);
}

#[test]
fn windows_come_back_in_the_state_they_were_in() {
    let (_one, desktop, [left, ..]) = desktop();
    let windows = open_windows(desktop, vec![[240, 150, 900, 700], [300, 200, 1050, 720]]);
    let [a, b] = windows[..] else {
        panic!("two windows")
    };
    let (small, before) = ([240, 150, 900, 700], b.edges());
    let small_edges = a.edges();
    let is_maximised = || unsafe { IsZoomed(a.h()) != 0 };
    unsafe { ShowWindowAsync(a.h(), SW_MAXIMIZE) };
    wait_until("the window to be maximised", is_maximised);
    // Windows makes a maximised window small once the user drags it.
    let pull = || {
        a.tell(EVENT_SYSTEM_MOVESIZESTART);
        unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
        wait_until("it to get small", || is_near(a.edges(), small_edges));
    };
    let let_go = || {
        a.move_to_the_left_edge();
        a.tell(EVENT_SYSTEM_MOVESIZEEND);
        wait_until("it to dock", || a.edges()[0] - left < 30 && !is_maximised());
    };
    let dock = || {
        pull();
        let_go();
    };
    let app = App::start();
    // Esc in such a drag. Windows gives it the size back, but does not maximise it.
    let full = a.edges();
    a.tell(EVENT_SYSTEM_MOVESIZESTART);
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    a.move_to_the_left_edge();
    let [x, y, right, bottom] = [full[0] - 2, full[1], full[2] + 2, full[3] + 2];
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(a.h(), null_mut(), x, y, right - x, bottom - y, flags) };
    a.tell(EVENT_SYSTEM_MOVESIZEEND);
    wait_until("it to be maximised after Esc", is_maximised);
    assert!(is_near(normal(a), small), "{:?}", normal(a));
    sleep(Duration::from_millis(500));
    // Then the user makes it small, and it stays so.
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("it to get small after Esc", || !is_maximised());
    sleep(Duration::from_millis(500));
    app.quit();
    sleep(Duration::from_millis(300));
    assert!(!is_maximised() && is_near(a.edges(), small_edges));
    unsafe { ShowWindowAsync(a.h(), SW_MAXIMIZE) };
    wait_until("it to be maximised for the next one", is_maximised);
    let app = app.start_again();
    // Windows can be so late with that size that the window was maximised again before it.
    let size_back = || unsafe {
        SetWindowPos(a.h(), null_mut(), x, y, right - x, bottom - y, flags);
    };
    a.tell(EVENT_SYSTEM_MOVESIZESTART);
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    a.move_to_the_left_edge();
    app.hold_up(|| {
        unsafe { ShowWindowAsync(a.h(), SW_MAXIMIZE) };
        wait_until("it to be maximised early", is_maximised);
        a.tell(EVENT_SYSTEM_MOVESIZEEND);
    });
    sleep(Duration::from_millis(60));
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("it to be small once more", || !is_maximised());
    size_back();
    wait_until("it to be maximised after a late Esc", is_maximised);
    sleep(Duration::from_millis(500));
    assert!(
        is_maximised() && is_near(normal(a), small),
        "{:?}",
        normal(a)
    );
    dock();
    // On its own it is maximised as well, which must not pass for how the user had it.
    app.press(FOCUSED);
    wait_until("it to fill the screen", || {
        a.edges()[2] - left > full[2] - full[0] - 60
    });
    sleep(Duration::from_millis(500));
    app.pick(FLOAT_ALL);
    // It is maximised all the time, but only now with the size that it had.
    wait_until("it to be maximised after floating", || {
        is_maximised() && is_near(normal(a), small)
    });
    sleep(Duration::from_millis(500));
    // fractalWM can be late, and then the window is small already when it hears of the drag, or
    // even of a change before that.
    app.hold_up(|| {
        a.tell(EVENT_OBJECT_LOCATIONCHANGE);
        pull();
    });
    let_go();
    app.pick(FLOAT_ALL);
    wait_until("it to be maximised after a late drag", is_maximised);
    sleep(Duration::from_millis(500));
    dock();
    app.quit();
    wait_until("it to be maximised after quitting", is_maximised);
    assert!(is_near(normal(a), small), "{:?}", normal(a));
    let app = app.start_again();
    wait_until("it to dock again", || !is_maximised());
    sleep(Duration::from_millis(500));
    unsafe { ShowWindowAsync(a.h(), SW_MINIMIZE) };
    sleep(Duration::from_millis(600));
    app.quit();
    assert!(unsafe { IsIconic(a.h()) } != 0);
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("it to be maximised after it was minimised", is_maximised);
    assert!(is_near(normal(a), small), "{:?}", normal(a));
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("it to get small", || is_near(a.edges(), small_edges));

    // Some apps minimise a window and then hide it, and keep an icon by the clock.
    let app = app.start_again();
    b.drag_to_the_left_edge();
    wait_until("the other to dock", || b.edges()[0] - left < 30);
    unsafe { ShowWindowAsync(b.h(), SW_MINIMIZE) };
    sleep(Duration::from_millis(600));
    unsafe { ShowWindowAsync(b.h(), SW_HIDE) };
    sleep(Duration::from_millis(600));
    let state = || unsafe { (IsWindowVisible(b.h()) != 0, IsIconic(b.h()) != 0) };
    assert_eq!(state(), (false, true));
    unsafe { ShowWindowAsync(b.h(), SW_RESTORE) };
    wait_until("it to be back where it was", || is_near(b.edges(), before));
    app.quit();
    drop(app);

    // One that has the screen gets the size it had before it was docked.
    let c = open_kind(FORM, desktop, vec![("Form".into(), [260, 180, 980, 700])])[0];
    let before = c.edges();
    let app = App::start();
    c.drag_to_the_left_edge();
    wait_until("the form to dock", || c.edges()[0] - left < 30);
    app.press(FOCUSED);
    wait_until(
        "the form to be maximised",
        || unsafe { IsZoomed(c.h()) } != 0,
    );
    sleep(Duration::from_millis(500));
    app.quit();
    wait_until("the form to be back", || is_near(c.edges(), before));
}

#[test]
fn windows_share_a_place_as_tabs() {
    let (_one, desktop, [left, top, right, bottom]) = desktop();
    let windows = open_windows(desktop, vec![[200, 150, 1000, 700], [300, 200, 1050, 720]]);
    let [a, b] = windows[..] else {
        panic!("two windows")
    };
    let before = [a.edges(), b.edges()];
    // Nobody can point at the middle of a window here, so the tabs come from a saved layout.
    let app = App::start();
    a.drag_to_the_left_edge();
    b.drag_to_the_left_edge();
    wait_until("both to dock", || {
        b.edges()[0] - left < 30 && a.edges()[1] - top < 30
    });
    app.quit();
    let saved = std::fs::read_to_string(app.layouts()).unwrap();
    let tabs: Vec<_> = saved.lines().filter(|l| l.starts_with("window")).collect();
    let board = saved.lines().find(|l| l.starts_with("board")).unwrap();
    let board = board.rsplit_once('\t').unwrap().0;
    let layout = format!(
        "fractalWM layouts 1\n{board}\t0\nrow\t1\t2\nstack\t0.5\t2\t0\n{}\n{}\ndesktop\t0.5\n",
        tabs[1], tabs[0]
    );
    std::fs::write(app.layouts(), layout).unwrap();

    // Both have the left half, below the row of tabs, and one of them shows.
    let app = app.start_again();
    let middle = (left + right) / 2;
    let in_place = |w: Win| {
        let [l, t, r, b] = w.edges();
        l - left < 30 && t - top > 30 && t - top < 120 && bottom - b < 30 && r <= middle
    };
    let shows = |front: Win, back: Win| {
        front.is_above(backdrop()) && backdrop().is_above(back) && in_place(front)
    };
    wait_until("the first tab", || shows(a, b));
    wait_until("the second to be ready behind it", || in_place(b));

    // Windows raises what the user clicks, and that would hide the row of tabs.
    sleep(Duration::from_millis(500));
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe { SetWindowPos(backdrop().h(), HWND_TOP, 0, 0, 0, 0, flags) };
    assert!(a.is_above(outlines()) && outlines().is_above(backdrop()));

    // With the keyboard, by going to the window, and with a click on its tab.
    app.press(NEXT_TAB);
    wait_until("the second tab", || shows(b, a));
    // Windows tells about the switch itself first.
    sleep(Duration::from_millis(500));
    a.tell(EVENT_SYSTEM_FOREGROUND);
    wait_until("the window that was picked", || shows(a, b));
    app.press(FOCUSED);
    wait_until("the tabs to fill the screen", || {
        a.edges()[2] == right && a.edges()[1] - top > 30
    });
    sleep(Duration::from_millis(500));
    // Maximising a tab covers the row, and the next tab gets that too. After that the row is back.
    let fills = |w: Win| is_maximised(w) && is_near(w.edges(), [left, top, right, bottom]);
    unsafe { ShowWindowAsync(a.h(), SW_MAXIMIZE) };
    wait_until("the first tab to be maximised", || fills(a));
    sleep(Duration::from_millis(500));
    app.press(NEXT_TAB);
    wait_until("the second tab to be maximised", || {
        fills(b) && !is_maximised(a)
    });
    sleep(Duration::from_millis(500));
    app.press(NEXT_TAB);
    wait_until("the first one again", || fills(a) && !is_maximised(b));
    sleep(Duration::from_millis(500));
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("the row to be back", || {
        !is_maximised(a) && a.edges()[2] == right && a.edges()[1] - top > 30
    });
    sleep(Duration::from_millis(500));
    app.press(NEXT_TAB);
    wait_until("the second tab there", || shows_alone(b, a));
    // The pointer is in the top left corner, which is on the first tab.
    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        unsafe { PostMessageW(backdrop().h(), message, 0, 0) };
    }
    wait_until("the first tab there", || shows_alone(a, b));
    app.press(EVERYTHING);
    wait_until("everything to be back in view", || shows(a, b));

    // Minimising or closing one leaves the other, without a row of tabs.
    unsafe { ShowWindowAsync(a.h(), SW_MINIMIZE) };
    wait_until("the other on its own", || b.edges()[1] - top < 30);
    unsafe { ShowWindowAsync(a.h(), SW_RESTORE) };
    wait_until("the first to show again", || shows(a, b));
    app.quit();
    wait_until("both to be back", || {
        is_near(a.edges(), before[0]) && is_near(b.edges(), before[1])
    });

    // The middle button closes the tab under the pointer.
    let app = app.start_again();
    wait_until("the tabs once more", || shows(a, b));
    sleep(Duration::from_millis(500));
    a.tell(EVENT_SYSTEM_FOREGROUND);
    app.press(FOCUSED);
    wait_until("the tabs to fill the screen once more", || {
        a.edges()[2] == right
    });
    sleep(Duration::from_millis(500));
    for message in [WM_MBUTTONDOWN, WM_MBUTTONUP] {
        unsafe { PostMessageW(backdrop().h(), message, 0, 0) };
    }
    wait_until("the first tab to close", || unsafe { IsWindow(a.h()) } == 0);
    wait_until("the other to have the screen", || {
        is_maximised(b) && is_near(b.edges(), [left, top, right, bottom])
    });
    app.quit();
    wait_until("the other to be back", || is_near(b.edges(), before[1]));
}

fn shows_alone(front: Win, back: Win) -> bool {
    front.is_above(backdrop()) && backdrop().is_above(back)
}

#[test]
fn a_view_with_a_name_is_there_after_a_restart() {
    let (_one, desktop, [left, top, right, bottom]) = desktop();
    let a = open_windows(desktop, vec![[200, 150, 1000, 700]])[0];
    let app = App::start();
    let fills = |w: Win| is_near(w.edges(), [left, top, right, bottom]);
    let is_half = || a.edges()[0] - left < 30 && a.edges()[2] < right - 60;
    a.drag_to_the_left_edge();
    wait_until("it to dock", is_half);
    app.press(FOCUSED);
    wait_until("it to fill the screen", || fills(a));

    // Something that scans files can have this one open, and then Windows doesn't let it change.
    wait_until("the layout to be saved", || app.layouts().exists());
    let scan = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(app.layouts())
        .unwrap();
    app.pick(NAME_VIEW);
    let ask = || Win(unsafe { FindWindowW(null(), wide("Save this view").as_ptr()) } as isize);
    wait_until("the question", || ask().0 != 0);
    unsafe {
        let field = GetDlgItem(ask().h(), 10);
        let text =
            |to: &mut [u16]| SendMessageW(field, WM_GETTEXT, to.len(), to.as_mut_ptr() as isize);
        let mut first = [0u16; 32];
        text(&mut first);
        assert!(first.starts_with(&"Window 0".encode_utf16().collect::<Vec<_>>()));
        SendMessageW(field, WM_SETTEXT, 0, wide("Mail & more").as_ptr() as isize);
        PostMessageW(ask().h(), WM_COMMAND, IDOK as usize, 0);
    }
    wait_until("the question to go", || ask().0 == 0);
    app.press(EVERYTHING);
    wait_until("everything", is_half);
    app.press(FIRST_VIEW);
    wait_until("the view", || fills(a));
    app.press(EVERYTHING);
    wait_until("everything once more", is_half);
    let scan = std::thread::spawn(move || {
        sleep(Duration::from_millis(600));
        drop(scan);
    });
    app.quit();
    scan.join().unwrap();
    assert!(
        std::fs::read_to_string(app.layouts())
            .unwrap()
            .contains("Mail & more")
    );

    let app = app.start_again();
    wait_until("the layout to be back", is_half);
    app.press(FIRST_VIEW);
    wait_until("the view to work again", || fills(a));
    app.pick(FORGET_FIRST_VIEW);
    app.press(EVERYTHING);
    wait_until("everything at the end", is_half);
    app.press(FIRST_VIEW);
    sleep(Duration::from_millis(500));
    assert!(is_half(), "a view that was removed does nothing");
    // Signing out right after a change. The changes until now are saved first.
    sleep(Duration::from_millis(1500));
    app.pick(NAME_VIEW);
    wait_until("the question again", || ask().0 != 0);
    unsafe { PostMessageW(ask().h(), WM_COMMAND, IDOK as usize, 0) };
    wait_until("the question to go again", || ask().0 == 0);
    sleep(Duration::from_millis(100));
    let saved = || std::fs::read_to_string(app.layouts()).unwrap();
    let count = |text: String| text.lines().filter(|l| l.starts_with("view")).count();
    let before = count(saved());
    unsafe { SendMessageW(find("fractalWM.Owner").h(), WM_ENDSESSION, 1, 0) };
    wait_until("it to be saved at once", || count(saved()) == before + 1);
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "a release can't pretend")]
fn every_monitor_has_its_own_layout() {
    let (_one, desktop, [left, top, right, bottom]) = desktop();
    let (width, height) = ((right - left) / 2, bottom - top);
    let middle = left + width;
    let one = format!("monitor One {left} {top} {width} {height} 1\n");
    let both = format!("{one}monitor Two {middle} {top} {width} {height} 1.25\n");
    let windows = open_windows(
        desktop,
        vec![
            [left + 90, 150, left + 700, 700],
            [middle + 90, 200, middle + 700, 720],
        ],
    );
    let [a, b] = windows[..] else {
        panic!("two windows")
    };
    let before = [a.edges(), b.edges()];
    let is_back = || is_near(a.edges(), before[0]) && is_near(b.edges(), before[1]);
    let half = width / 2;

    let app = App::start_with(&both);
    a.drag_to_the_left_edge();
    wait_until("it to dock on the first monitor", || {
        a.edges()[0] - left < 30 && (a.edges()[2] - left - half).abs() < 30
    });
    // The pointer is on the first monitor, so that is where this drag goes. Esc calls it off.
    b.hold_at_the_left_edge();
    wait_until("the first to make room", || a.edges()[0] - left > 60);
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(b.h(), null_mut(), middle + 90, 200, 0, 0, flags) };
    b.tell(EVENT_SYSTEM_MOVESIZEEND);
    wait_until("the first to take the room back", || {
        a.edges()[0] - left < 30 && is_near(b.edges(), before[1])
    });
    b.drag_to_the_left_edge();
    wait_until("the other to come over and dock there", || {
        b.edges()[0] - left < 30 && b.edges()[2] < middle && a.edges()[0] - left > 60
    });
    app.quit();
    wait_until("each to be back on its own monitor", is_back);
    let saved = std::fs::read_to_string(app.layouts()).unwrap();

    // A maximised window that comes back after Esc is maximised on its own monitor again.
    std::fs::remove_file(app.layouts()).unwrap();
    let app = app.start_again();
    let is_maximised = || unsafe { IsZoomed(b.h()) != 0 };
    let own = normal(b);
    unsafe { ShowWindowAsync(b.h(), SW_MAXIMIZE) };
    wait_until("it to be maximised", is_maximised);
    sleep(Duration::from_millis(500));
    let (full, flags) = (b.edges(), SWP_NOZORDER | SWP_NOACTIVATE);
    for a_is_docked in [false, true] {
        if a_is_docked {
            a.drag_to_the_left_edge();
            wait_until("the first to dock once more", || a.edges()[0] - left < 30);
        }
        b.tell(EVENT_SYSTEM_MOVESIZESTART);
        unsafe { ShowWindowAsync(b.h(), SW_RESTORE) };
        b.move_to_the_left_edge();
        sleep(Duration::from_millis(600));
        let [x, y, r, d] = [full[0] - 2, full[1], full[2] + 2, full[3] + 2];
        unsafe { SetWindowPos(b.h(), null_mut(), x, y, r - x, d - y, flags) };
        b.tell(EVENT_SYSTEM_MOVESIZEEND);
        wait_until("it to be maximised after Esc", is_maximised);
        sleep(Duration::from_millis(600));
        assert!(is_maximised() && is_near(normal(b), own), "{:?}", normal(b));
    }
    app.quit();
    unsafe { ShowWindowAsync(b.h(), SW_RESTORE) };
    wait_until("each to be back on its own monitor again", is_back);
    std::fs::write(app.layouts(), &saved).unwrap();

    // Both saved layouts can want the same windows. Each goes to the monitor that it is on.
    let mut lines = saved.lines();
    let (first, board) = (lines.next().unwrap(), lines.collect::<Vec<_>>().join("\n"));
    let on = |name: &str| board.replace("\tOne\t", &format!("\t{name}\t"));
    let twice = format!("{first}\n{}\n{}\n", on("One"), on("Two"));
    std::fs::write(app.layouts(), twice).unwrap();
    let app = app.start_again();
    wait_until("one to dock on each monitor", || {
        let ([al, _, ar, _], [bl, _, br, _]) = (a.edges(), b.edges());
        let is_half = |l: i32, r: i32| l < 30 && r > half / 2 && r < width - 60;
        is_half(al - left, ar - left) && is_half(bl - middle, br - middle)
    });
    app.quit();
    wait_until("each to be back after that", is_back);

    // A saved layout can want a window that is on another monitor now.
    std::fs::write(app.layouts(), saved.replace("\tOne\t", "\tTwo\t")).unwrap();
    let app = app.start_again();
    let on_two = || {
        let ([l, .., b0], [al, _, ar, _]) = (b.edges(), a.edges());
        l >= middle && l - middle < 30 && bottom - b0 < 30 && al - middle > 60 && ar < right
    };
    wait_until("both to dock on the second monitor", on_two);
    let fills_two = |bottom: i32| {
        let mut all = windows.iter();
        all.any(|w| is_near(w.edges(), [middle, top, right, bottom]))
    };
    app.press(FOCUSED);
    wait_until("one to fill the second monitor only", || fills_two(bottom));
    app.press(EVERYTHING);
    wait_until("both to be back in view", on_two);

    // Unplugged, its windows float on the one that is left. Its layout comes back with it.
    let changed = || unsafe { PostMessageW(find("fractalWM.Owner").h(), WM_DISPLAYCHANGE, 0, 0) };
    app.pretend(&one);
    changed();
    wait_until("both to float", is_back);
    sleep(Duration::from_millis(600));
    app.pretend(&both);
    changed();
    wait_until("both to dock on it again", on_two);

    // Another size.
    app.press(FOCUSED);
    wait_until("one to fill it once more", || fills_two(bottom));
    app.pretend(&both.replace(
        &format!(" {height} 1.25"),
        &format!(" {} 1.25", height - 200),
    ));
    changed();
    wait_until("it to be lower", || fills_two(bottom - 200));
    app.quit();
    wait_until("each to be back once more", is_back);

    // With a taskbar at an edge, the pointer ends up on that.
    let app = app.start_again();
    app.pretend(&one.replace(" 1\n", " 1 40\n"));
    changed();
    app.pick(FLOAT_ALL);
    wait_until("both to float below the bar", is_back);
    sleep(Duration::from_millis(600));
    a.drag_to_the_left_edge();
    wait_until("it to dock below the bar", || {
        let [l, t, ..] = a.edges();
        l - left < 30 && (40..70).contains(&(t - top))
    });
}

/// What to pretend for a window that Windows shows on every virtual desktop.
const ON_ALL_DESKTOPS: usize = 99;

fn cloak(w: Win, on: bool) {
    let on = on as i32;
    unsafe { DwmSetWindowAttribute(w.h(), DWMWA_CLOAK as u32, (&raw const on).cast(), 4) };
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "a release can't pretend")]
fn every_virtual_desktop_has_its_own_layout() {
    let (_one, desktop, [left, _, right, _]) = desktop();
    let windows = open_windows(
        desktop,
        vec![
            [200, 150, 1000, 700],
            [300, 200, 1050, 720],
            [400, 100, 1000, 600],
            [500, 300, 900, 650],
        ],
    );
    let [a, b, c, everywhere] = windows[..] else {
        panic!("four windows")
    };
    let all = || windows.iter().map(|w| w.edges()).collect::<Vec<_>>();
    let before = all();
    let name = wide("fractalWM.Desktop");
    let put = |w: Win, on: usize| unsafe { SetPropW(w.h(), name.as_ptr(), on as HANDLE) };
    for (w, on) in [(a, 1), (b, 1), (c, 2), (everywhere, ON_ALL_DESKTOPS)] {
        put(w, on);
    }
    cloak(c, true);
    let is_docked = |w: Win| w.edges()[0] - left < 30 && w.edges()[2] < right - 60;
    let is_shown = || unsafe { IsWindowVisible(backdrop().h()) != 0 };
    let app = App::start_with("desktop 1");
    let go = |app: &App, to: usize, here: &[Win]| {
        app.pretend(&format!("desktop {to}"));
        for w in windows.iter() {
            cloak(*w, *w != everywhere && !here.contains(w));
        }
    };

    a.drag_to_the_left_edge();
    wait_until("the first to dock", || is_docked(a) && is_shown());
    let docked = a.edges();
    go(&app, 2, &[c]);
    wait_until("the other desktop to be bare", || !is_shown());
    c.drag_to_the_left_edge();
    wait_until("another to dock there", || is_docked(c) && is_shown());
    assert_eq!(
        a.edges(),
        docked,
        "nothing moves on a desktop that is not in view"
    );
    // One that has no windows of its own.
    go(&app, 3, &[]);
    wait_until("an empty desktop to be bare", || !is_shown());
    everywhere.drag_to_the_left_edge();
    wait_until("the shared one to dock", || is_docked(everywhere));
    go(&app, 1, &[a, b]);
    wait_until("it to float there", || !is_docked(everywhere));
    sleep(Duration::from_millis(400));
    assert!(is_docked(a) && is_shown(), "the first layout is as it was");
    // A window that is on all desktops has a place on each, and keeps it.
    everywhere.drag_to_the_left_edge();
    let both = || is_docked(everywhere) && a.edges()[0] - left > 60;
    wait_until("the shared one to dock here too", both);
    go(&app, 3, &[]);
    wait_until("its place on the empty desktop", || is_docked(everywhere));
    go(&app, 2, &[c]);
    wait_until("the second layout without it", || {
        is_docked(c) && !is_docked(everywhere)
    });
    go(&app, 1, &[a, b]);
    wait_until("both on the first", both);
    // While the Desktop is on its own, it is past the edge of the screen. It has to come back.
    app.show_the_desktop();
    wait_until("it to be away", || everywhere.edges()[0] > right);
    go(&app, 2, &[c]);
    wait_until("it to float on the second", || {
        let [l, _, r, _] = everywhere.edges();
        is_docked(c) && l > left + 60 && r < right
    });
    go(&app, 1, &[a, b]);
    sleep(Duration::from_millis(600));
    app.press(EVERYTHING);
    wait_until("both on the first again", both);
    app.pick(FLOAT_ALL);
    wait_until("both to float", || !is_shown());
    // The layout of the empty desktop doesn't come along to one where nothing is docked.
    go(&app, 3, &[]);
    wait_until("its place there once more", || is_docked(everywhere));
    go(&app, 1, &[a, b]);
    wait_until("nothing docked here", || !is_shown());
    sleep(Duration::from_millis(400));
    assert!(!is_docked(everywhere), "it was not docked here");
    go(&app, 3, &[]);
    wait_until("its place there as before", || is_docked(everywhere));
    go(&app, 1, &[a, b]);
    wait_until("nothing docked here again", || !is_shown());
    a.drag_to_the_left_edge();
    wait_until("the first on its own again", || is_docked(a) && is_shown());
    // Sent to the other desktop, a window leaves its place there.
    put(a, 2);
    cloak(a, true);
    wait_until("the backdrop to go with it", || !is_shown());
    go(&app, 2, &[a, c]);
    wait_until("the second layout", || is_docked(c) && is_shown());
    a.drag_to_the_left_edge();
    wait_until("both to be docked there", || {
        is_docked(a) && c.edges()[0] - left > 60
    });
    go(&app, 1, &[b]);
    wait_until("the first to be bare", || !is_shown());
    b.drag_to_the_left_edge();
    wait_until("the last one to dock", || is_docked(b));
    // Signing out saves the last titles, also on a desktop that is not in view.
    sleep(Duration::from_millis(1500));
    let title = wide("Window 2, saved");
    unsafe { SendMessageW(c.h(), WM_SETTEXT, 0, title.as_ptr() as isize) };
    sleep(Duration::from_millis(500));
    unsafe { SendMessageW(find("fractalWM.Owner").h(), WM_ENDSESSION, 1, 0) };
    app.kill();
    let saved = std::fs::read_to_string(app.layouts()).unwrap();
    assert!(saved.contains("Window 2, saved"));
    wait_until("all of them to be back", || {
        all()
            .iter()
            .zip(&before)
            .all(|(is, was)| is_near(*is, *was))
    });

    // Both layouts come back, each when its desktop is in view.
    let app = app.start_again();
    wait_until("the last one to be back", || is_docked(b));
    assert!(is_near(c.edges(), before[2]));
    go(&app, 2, &[a, c]);
    wait_until("the others to be back", || {
        is_docked(a) && c.edges()[0] - left > 60
    });
    app.quit();
}

const STARTS: &str = "Run";
const SWITCHED_OFF: &str = "Explorer\\StartupApproved\\Run";

fn read_value(key: &str) -> Option<Vec<u8>> {
    let key = wide(&format!("{}\\{key}", registry()));
    let (mut data, mut size) = (vec![0u8; 1024], 1024);
    let failed = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("fractalWM").as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    data.truncate(size as usize);
    (failed == 0).then_some(data)
}

fn write_value(key: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    let key = wide(&format!("{}\\{key}", registry()));
    let failed = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            wide("fractalWM").as_ptr(),
            kind,
            data.as_ptr().cast(),
            data.len() as u32,
        )
    };
    assert_eq!(failed, 0);
}

/// Open the menu of the icon by the clock, and look for the tick.
fn starts_at_sign_in() -> bool {
    let owner = find("fractalWM.Owner").h();
    let menu = || unsafe {
        let w = FindWindowW(wide("#32768").as_ptr(), null());
        (IsWindowVisible(w) != 0).then_some(w)
    };
    unsafe {
        PostMessageW(owner, WM_APP + 1, 0, WM_RBUTTONUP as isize);
        wait_until("the menu", || menu().is_some());
        let items = SendMessageW(menu().unwrap(), MN_GETHMENU, 0, 0) as HMENU;
        let state = GetMenuState(items, SIGN_IN as u32, MF_BYCOMMAND);
        assert_ne!(state, u32::MAX, "the item is not in the menu");
        PostMessageW(owner, WM_CANCELMODE, 0, 0);
        wait_until("the menu to go", || menu().is_none());
        state & MF_CHECKED != 0
    }
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "a release can't pretend")]
fn it_starts_at_sign_in_only_when_asked() {
    let _one = desktop();
    let app = App::start();
    let text = |s: &str| -> Vec<u8> { wide(s).iter().flat_map(|c| c.to_le_bytes()).collect() };
    let this = text(&format!("\"{}\"", env!("CARGO_BIN_EXE_fractalwm")));
    let is_set = || read_value(STARTS).as_ref() == Some(&this);
    assert!(!starts_at_sign_in());
    assert_eq!(read_value(STARTS), None);

    // On a new account the key is not there yet, and neither is it here.
    app.pick(SIGN_IN);
    wait_until("it to be on", is_set);
    assert!(starts_at_sign_in());

    // Task Manager switches it off with a mark of its own.
    let mut mark = [0u8; 12];
    mark[0] = 3;
    write_value(SWITCHED_OFF, REG_BINARY, &mark);
    assert!(!starts_at_sign_in());
    app.pick(SIGN_IN);
    wait_until("the mark to go", || read_value(SWITCHED_OFF).is_none());
    wait_until("it to be on again", is_set);
    assert!(starts_at_sign_in());

    app.pick(SIGN_IN);
    wait_until("it to be off", || read_value(STARTS).is_none());

    // The program was somewhere else before.
    write_value(STARTS, REG_SZ, &text("\"C:\\Old\\fractalwm.exe\""));
    assert!(!starts_at_sign_in());
    app.pick(SIGN_IN);
    wait_until("it to start from here", is_set);
    app.quit();
}
