//! Puts every window back where it was, also when fractalWM is killed.
//!
//! The places are kept in a small file. A second copy of fractalWM waits for the first one to end,
//! and if the file is still there by then, the first one did not get to clean up.

use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::Duration;
use std::{env, fs, io};

use fractalwm::layout::{Rect, WindowId};
use windows_sys::Win32::Foundation::{CloseHandle, POINT, RECT};
use windows_sys::Win32::System::Threading::{
    INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::{self, hwnd};

/// Where a window goes when fractalWM lets go of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    process: u32,
    maximised: bool,
    /// In the coordinates Windows uses for placements, which start at the work area.
    normal: [i32; 4],
}

impl Place {
    /// The place a window has now.
    pub fn of(w: WindowId) -> Self {
        let mut p = empty();
        unsafe { GetWindowPlacement(hwnd(w), &mut p) };
        let (r, maximised) = (p.rcNormalPosition, win::is_maximised(w));
        let normal = if maximised || win::is_minimised(w) {
            [r.left, r.top, r.right, r.bottom]
        } else {
            // For a window that Windows docked itself, the placement says where it was before that.
            let r = win::outer(w);
            let (screen, area) = win::screen_at(r);
            let (dx, dy) = ((area.x - screen.x) as i32, (area.y - screen.y) as i32);
            [r.left - dx, r.top - dy, r.right - dx, r.bottom - dy]
        };
        Place {
            process: win::process(w),
            maximised,
            normal,
        }
    }

    /// Put `w` back, unless its handle now belongs to another app's window.
    pub fn apply(&self, w: WindowId) {
        if win::process(w) != self.process {
            return;
        }
        let [left, top, right, bottom] = self.normal;
        if !win::is_visible(w) {
            // Only move it. Its app decides when to show it.
            let (screen, area) = win::screen_at(RECT {
                left,
                top,
                right,
                bottom,
            });
            let (x, y) = (
                left + (area.x - screen.x) as i32,
                top + (area.y - screen.y) as i32,
            );
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
            unsafe { SetWindowPos(hwnd(w), null_mut(), x, y, right - left, bottom - top, flags) };
            return;
        }
        let mut p = empty();
        let minimised = win::is_minimised(w);
        p.flags = WPF_ASYNCWINDOWPLACEMENT;
        if minimised && self.maximised {
            p.flags |= WPF_RESTORETOMAXIMIZED;
        }
        p.showCmd = match (minimised, self.maximised) {
            (true, _) => SW_SHOWMINNOACTIVE,
            (_, true) => SW_SHOWMAXIMIZED,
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
pub const LAYOUTS: &str = "layouts.txt";

fn folder() -> PathBuf {
    let base = env::var_os("LOCALAPPDATA").map_or_else(env::temp_dir, PathBuf::from);
    base.join("fractalWM")
}

fn file() -> PathBuf {
    folder().join(PLACES)
}

/// The first line has the process that wrote the file, and whether Windows' own snapping was on.
/// Then one line for each window.
pub fn save(places: &Places, snapping: bool) -> io::Result<()> {
    let mut text = format!("{} {}\n", std::process::id(), snapping as u8);
    for (w, p) in places {
        let [l, t, r, b] = p.normal;
        text += &format!("{w} {} {} {l} {t} {r} {b}\n", p.process, p.maximised as u8);
    }
    store(PLACES, &text)
}

/// Write one of our files. It is written aside first, so that being killed halfway leaves the old
/// one whole.
pub fn store(name: &str, text: &str) -> io::Result<()> {
    let file = folder().join(name);
    let new = file.with_extension("new");
    fs::create_dir_all(folder())?;
    fs::write(&new, text)?;
    fs::rename(new, file)
}

pub fn stored(name: &str) -> String {
    let file = folder().join(name);
    patiently(100, || fs::read_to_string(&file)).unwrap_or_default()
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

fn load() -> Option<(u32, Places, bool)> {
    let text = patiently(100, || fs::read_to_string(file())).ok()?;
    let mut lines = text.lines();
    let (writer, snapping) = lines.next()?.split_once(' ')?;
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
    Some((writer.parse().ok()?, places, snapping != "0"))
}

/// Put everything back that the file knows about. With a process, only if that one wrote it: when
/// fractalWM is started again at once, the file already belongs to the next copy.
pub fn restore(from: Option<u32>) {
    let Some((writer, places, snapping)) = load() else {
        return;
    };
    if from.is_some_and(|process| process != writer) {
        return;
    }
    put_back(&places, snapping);
}

pub fn put_back(places: &Places, snapping: bool) {
    let apply = || places.iter().for_each(|(&w, place)| place.apply(w));
    apply();
    // An app changes the size of a window that comes to a monitor with another scale. Once it has
    // arrived, it keeps the size it gets.
    let monitors = win::monitors();
    if monitors.windows(2).any(|pair| pair[0].dpi != pair[1].dpi) {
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

/// The place for a floating window that the user moved or resized while it was out of its place.
pub fn moved(place: Place, from: Rect, to: Rect) -> Place {
    let [l, t, r, b] = place.normal;
    let by = |is: f64, was: f64| (is - was).round() as i32;
    Place {
        normal: [
            l + by(to.x, from.x),
            t + by(to.y, from.y),
            r + by(to.right(), from.right()),
            b + by(to.bottom(), from.bottom()),
        ],
        ..place
    }
}
