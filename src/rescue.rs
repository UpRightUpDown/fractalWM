//! Puts every window back where it was, also when fractalWM is killed.
//!
//! The places are kept in a small file. A second copy of fractalWM waits for the first one to end,
//! and if the file is still there by then, the first one did not get to clean up.

use std::collections::HashMap;
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::null;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use std::{env, fs, io};

use fractalwm::layout::{Rect, WindowId};
use fractalwm::saved::{self, Board};
use fractalwm::scene::float_place;
use windows_sys::Win32::Foundation::{CloseHandle, POINT, RECT};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, ReleaseMutex, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::{self, Snapping, hwnd};

/// Where a window goes when fractalWM lets go of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    process: u32,
    pub maximised: bool,
    /// In the coordinates Windows uses for placements, which start at the work area.
    normal: [i32; 4],
}

impl Place {
    /// The place a window has now.
    pub fn of(w: WindowId) -> Self {
        let mut p = empty();
        unsafe { GetWindowPlacement(hwnd(w), &mut p) };
        // Asked on its own, the state could already be another than the one this place is from.
        let (r, maximised) = (p.rcNormalPosition, p.showCmd == SW_SHOWMAXIMIZED as u32);
        if maximised || win::is_minimised(w) {
            return Place {
                process: win::process(w),
                maximised,
                normal: [r.left, r.top, r.right, r.bottom],
            };
        }
        // For a window that Windows docked itself, the placement says where it was before that.
        Place::at(w, win::outer(w))
    }

    /// A place on the screen for the whole of a window, with its invisible borders.
    pub fn at(w: WindowId, r: RECT) -> Self {
        let (screen, area) = win::screen_at(r);
        let (dx, dy) = ((area.x - screen.x) as i32, (area.y - screen.y) as i32);
        Place {
            process: win::process(w),
            maximised: false,
            normal: [r.left - dx, r.top - dy, r.right - dx, r.bottom - dy],
        }
    }

    /// The same, but on the monitor that `home` is on. Windows maximises a window on the monitor
    /// that has its normal place.
    pub fn moved_to(&self, w: WindowId, home: Rect) -> Self {
        let [left, top, right, bottom] = self.normal;
        let normal = RECT {
            left,
            top,
            right,
            bottom,
        };
        let (from, to) = (win::monitor_at(normal), win::monitor_at(win::to_rect(home)));
        if from == to {
            return *self;
        }
        // This counts from the work area, and not from the corner of the monitor.
        let normal = win::from_rect(normal);
        let normal = Rect {
            x: normal.x + from.1.x - from.0.x,
            y: normal.y + from.1.y - from.0.y,
            ..normal
        };
        let normal = float_place(normal, from.1, to.1).0;
        Place {
            maximised: self.maximised,
            ..Place::at(w, win::to_rect(normal))
        }
    }

    /// Put `w` back, unless its handle now belongs to another app's window.
    pub fn apply(&self, w: WindowId) {
        if win::process(w) != self.process {
            return;
        }
        let [left, top, right, bottom] = self.normal;
        let mut p = empty();
        let minimised = win::is_minimised(w);
        p.flags = WPF_ASYNCWINDOWPLACEMENT;
        if minimised && self.maximised {
            p.flags |= WPF_RESTORETOMAXIMIZED;
        }
        p.showCmd = match (win::is_visible(w), minimised, self.maximised) {
            // Only move it. Its app decides when to show it.
            (false, ..) => SW_HIDE,
            (_, true, _) => SW_SHOWMINNOACTIVE,
            (.., true) => SW_SHOWMAXIMIZED,
            _ => SW_SHOWNOACTIVATE,
        } as u32;
        p.ptMaxPosition = POINT { x: -1, y: -1 };
        p.rcNormalPosition = RECT {
            left,
            top,
            right,
            bottom,
        };
        unsafe { SetWindowPlacement(hwnd(w), &p) };
    }
}

fn empty() -> WINDOWPLACEMENT {
    let mut p: WINDOWPLACEMENT = unsafe { zeroed() };
    p.length = size_of::<WINDOWPLACEMENT>() as u32;
    p
}

pub type Places = HashMap<WindowId, Place>;

const PLACES: &str = "windows.txt";
/// The layouts, for the next start.
const LAYOUTS: &str = "layouts.txt";

fn folder() -> PathBuf {
    let base = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from);
    base.join("fractalWM")
}

fn file() -> PathBuf {
    folder().join(PLACES)
}

/// The first line has the process that wrote the file, and how Windows' own snapping was.
/// Then one line for each window.
pub fn save(places: &Places, snapping: Snapping) -> io::Result<()> {
    let (on, at_edges) = (snapping.on as u8, snapping.at_edges as u8);
    let mut text = format!("{} {on} {at_edges}\n", std::process::id());
    for (w, p) in places {
        let [l, t, r, b] = p.normal;
        text += &format!("{w} {} {} {l} {t} {r} {b}\n", p.process, p.maximised as u8);
    }
    // After a power cut there is nothing to put back.
    store(PLACES, &text, false)
}

/// Write one of our files. It is written aside first, so that being killed halfway leaves the old
/// one whole.
fn store(name: &str, text: &str, survives_power_cut: bool) -> io::Result<()> {
    let file = folder().join(name);
    let new = file.with_extension("new");
    fs::create_dir_all(folder())?;
    let mut out = fs::File::create(&new)?;
    out.write_all(text.as_bytes())?;
    if survives_power_cut {
        out.sync_all()?;
    }
    drop(out);
    fs::rename(new, file)
}

pub fn store_layouts(text: &str) -> io::Result<()> {
    store(LAYOUTS, text, true)
}

/// The layouts as they are now, while the file still has older ones.
static KEPT: Mutex<Option<String>> = Mutex::new(None);

pub fn keep_layouts(text: Option<String>) {
    *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = text;
}

/// There is no time left to wait until it is quiet.
pub fn store_kept_layouts() {
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(text) = kept {
        let _ = patiently(10, || store_layouts(&text));
    }
}

/// The saved layouts. A file that can't be read or used is kept aside, because the next save would
/// write over it.
pub fn stored_layouts() -> Vec<Board> {
    let file = folder().join(LAYOUTS);
    let text = patiently(100, || fs::read_to_string(&file));
    let boards = saved::read(text.as_deref().unwrap_or_default());
    let is_lost = match &text {
        Ok(text) => boards.is_empty() && text.lines().count() > 1,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    };
    if is_lost {
        let _ = fs::rename(&file, file.with_extension("old"));
    }
    boards
}

/// Try more often, 20 ms apart. Something that scans files can have ours open for a moment, and
/// Windows refuses to change it then.
pub fn patiently<T>(tries: u32, act: impl Fn() -> io::Result<T>) -> io::Result<T> {
    use io::ErrorKind::{InvalidData, NotFound};
    for _ in 1..tries {
        match act() {
            Err(e) if !matches!(e.kind(), NotFound | InvalidData) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
    act()
}

fn load() -> Option<(u32, Places, Snapping)> {
    let text = patiently(100, || fs::read_to_string(file())).ok()?;
    let mut lines = text.lines();
    let mut first = lines.next()?.split(' ');
    let writer = first.next()?.parse().ok()?;
    let mut is_on = || first.next() != Some("0");
    let snapping = Snapping {
        on: is_on(),
        at_edges: is_on(),
    };
    let places = lines
        .filter_map(|line| {
            let n: Vec<i64> = line.split(' ').map_while(|n| n.parse().ok()).collect();
            let &[w, process, maximised, l, t, r, b] = n.as_slice() else {
                return None;
            };
            let normal = [l as i32, t as i32, r as i32, b as i32];
            let place = Place {
                process: process as u32,
                maximised: maximised != 0,
                normal,
            };
            Some((w as WindowId, place))
        })
        .collect();
    Some((writer, places, snapping))
}

/// Put everything back that the file knows about. With a process, only if that one wrote it: when
/// fractalWM is started again at once, the file already belongs to the next copy.
pub fn restore(from: Option<u32>) {
    // The copy that waited and the next fractalWM can get here together. Then one could delete what
    // the other has just written.
    let turn = unsafe { CreateMutexW(null(), 0, win::wide("fractalWM.Rescue").as_ptr()) };
    unsafe { WaitForSingleObject(turn, 10_000) };
    restore_now(from);
    unsafe {
        ReleaseMutex(turn);
        CloseHandle(turn);
    }
}

fn restore_now(from: Option<u32>) {
    let Some((writer, places, snapping)) = load() else {
        return;
    };
    if from.is_some_and(|process| process != writer) {
        return;
    }
    put_back(&places, snapping);
}

pub fn put_back(places: &Places, snapping: Snapping) {
    // Windows raises a window when it maximises it, so begin with the one at the bottom.
    let mut stack = win::stack();
    stack.retain(|w| places.contains_key(w));
    let apply = || stack.iter().rev().for_each(|w| places[w].apply(*w));
    // An app changes the size of a window that comes to a monitor with another scale. A window of
    // Windows Forms that is not maximised any more goes back to where it was before by itself.
    // After that, both keep the size they get.
    let monitors = win::monitors();
    let has_scales = monitors.windows(2).any(|pair| pair[0].dpi != pair[1].dpi);
    let gets_small = |w: &WindowId| win::is_maximised(*w) && !places[w].maximised;
    let is_twice = has_scales || stack.iter().any(gets_small);
    apply();
    if is_twice {
        std::thread::sleep(Duration::from_millis(200));
        apply();
    }
    win::set_snapping(snapping);
    let _ = patiently(100, || fs::remove_file(file()));
}

/// Start the copy that waits for this one to end.
pub fn start_guard() -> io::Result<()> {
    let me = std::process::id().to_string();
    std::process::Command::new(env::current_exe()?)
        .args(["--guard", &me])
        .spawn()
        .map(drop)
}

/// What that copy does.
pub fn guard(process: u32) {
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, process);
        if !handle.is_null() {
            WaitForSingleObject(handle, INFINITE);
            CloseHandle(handle);
        }
    }
    restore(Some(process));
}
