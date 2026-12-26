//! What fractalWM does to the windows of other programs, as a list that both the program and its
//! helper for administrator windows know. The helper does nothing that is not in here.

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, GetLastError, HWND, POINT, RECT, SetLastError,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::layout::WindowId;

/// The numbers of one message.
const NUMBERS: usize = 7;
pub const SIZE: usize = NUMBERS * 8;
/// No screen is larger than this, and Windows itself takes no more.
const FAR: i64 = 32_767;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// Move the whole of a window, with its invisible borders. The app does it in its own time.
    Place {
        w: WindowId,
        at: [i32; 2],
        size: Option<[i32; 2]>,
    },
    /// Put it directly below `above`. An app that is busy gets there later, and by then it belongs
    /// below `later`.
    Below {
        w: WindowId,
        above: WindowId,
        later: WindowId,
    },
    /// Maximise it, or take it out of that state.
    Show { w: WindowId, maximised: bool },
    /// Give it the place it had, whether it is minimised or not. The place is in the coordinates
    /// that Windows uses for placements.
    PutBack {
        w: WindowId,
        maximised: bool,
        normal: [i32; 4],
    },
}

fn hwnd(w: WindowId) -> HWND {
    w as HWND
}

/// Whether an app is there to do what it is told, or is too busy.
pub fn answers(w: WindowId) -> bool {
    let mut result = 0;
    unsafe {
        SetLastError(0);
        let flags = SMTO_ABORTIFHUNG;
        SendMessageTimeoutW(hwnd(w), WM_NULL, 0, 0, flags, 30, &mut result) != 0
            // Windows does not let us ask one that runs as administrator.
            || GetLastError() == ERROR_ACCESS_DENIED && IsHungAppWindow(hwnd(w)) == 0
    }
}

impl Act {
    /// The window it is about.
    pub fn window(&self) -> WindowId {
        match *self {
            Act::Place { w, .. }
            | Act::Below { w, .. }
            | Act::Show { w, .. }
            | Act::PutBack { w, .. } => w,
        }
    }

    /// Do it. False when Windows refuses, because the window's program runs as administrator.
    pub fn run(&self) -> bool {
        unsafe {
            SetLastError(0);
            let done = match *self {
                Act::Place { w, at, size } => {
                    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
                    let flags = flags | SWP_ASYNCWINDOWPOS;
                    let ([x, y], [cx, cy]) = (at, size.unwrap_or_default());
                    let flags = if size.is_some() {
                        flags
                    } else {
                        flags | SWP_NOSIZE
                    };
                    SetWindowPos(hwnd(w), null_mut(), x, y, cx, cy, flags)
                }
                Act::Below { w, above, later } => {
                    let (above, flags) = if answers(w) {
                        (above, 0)
                    } else {
                        (later, SWP_ASYNCWINDOWPOS)
                    };
                    // File Explorer stays where it is unless its owner is left out of it.
                    let flags =
                        flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                    SetLastError(0);
                    SetWindowPos(hwnd(w), hwnd(above), 0, 0, 0, 0, flags)
                }
                Act::Show { w, maximised } => {
                    let how = if maximised {
                        SW_SHOWMAXIMIZED
                    } else {
                        SW_SHOWNOACTIVATE
                    };
                    ShowWindowAsync(hwnd(w), how)
                }
                Act::PutBack {
                    w,
                    maximised,
                    normal: [left, top, right, bottom],
                } => {
                    let mut p: WINDOWPLACEMENT = zeroed();
                    p.length = size_of::<WINDOWPLACEMENT>() as u32;
                    let (is_visible, is_minimised) = (IsWindowVisible(hwnd(w)), IsIconic(hwnd(w)));
                    p.flags = WPF_ASYNCWINDOWPLACEMENT;
                    if is_minimised != 0 && maximised {
                        p.flags |= WPF_RESTORETOMAXIMIZED;
                    }
                    p.showCmd = match (is_visible != 0, is_minimised != 0, maximised) {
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
                    SetWindowPlacement(hwnd(w), &p)
                }
            };
            done != 0 || GetLastError() != ERROR_ACCESS_DENIED
        }
    }

    pub fn write(&self) -> [u8; SIZE] {
        let window = |w: WindowId| w as i64;
        let numbers: [i64; NUMBERS] = match *self {
            Act::Place {
                w,
                at: [x, y],
                size,
            } => {
                let [cx, cy] = size.unwrap_or_default().map(i64::from);
                let has_size = size.is_some() as i64;
                [1, window(w), x.into(), y.into(), has_size, cx, cy]
            }
            Act::Below { w, above, later } => [2, window(w), window(above), window(later), 0, 0, 0],
            Act::Show { w, maximised } => [3, window(w), maximised as i64, 0, 0, 0, 0],
            Act::PutBack {
                w,
                maximised,
                normal,
            } => {
                let [l, t, r, b] = normal.map(i64::from);
                [4, window(w), maximised as i64, l, t, r, b]
            }
        };
        let mut out = [0; SIZE];
        // Windows does the same to a place that is too far away, such as one past the edge of
        // several wide screens.
        let numbers = match *self {
            Act::Place { .. } | Act::PutBack { .. } => {
                let [what, w, rest @ ..] = numbers;
                let [a, b, c, d, e] = rest.map(|n| n.clamp(-FAR, FAR));
                [what, w, a, b, c, d, e]
            }
            _ => numbers,
        };
        for (to, n) in out.as_chunks_mut::<8>().0.iter_mut().zip(numbers) {
            *to = n.to_le_bytes();
        }
        out
    }

    /// Any program of the user can write such a message, so what makes no sense is refused.
    pub fn read(from: &[u8; SIZE]) -> Option<Act> {
        let mut n = [0i64; NUMBERS];
        for (to, bytes) in n.iter_mut().zip(from.as_chunks::<8>().0) {
            *to = i64::from_le_bytes(*bytes);
        }
        // The numbers around zero are not windows. Windows reads them as an order, such as to stay
        // on top of everything.
        let window = |n: i64| WindowId::try_from(n).ok().filter(|w| !(-3..=1).contains(w));
        let yes = |n: i64| [false, true].get(usize::try_from(n).ok()?).copied();
        let far = |n: i64| (-FAR..=FAR).contains(&n).then_some(n as i32);
        let long = |n: i64| (0..=FAR).contains(&n).then_some(n as i32);
        let w = window(n[1])?;
        Some(match n[0] {
            1 => Act::Place {
                w,
                at: [far(n[2])?, far(n[3])?],
                size: match yes(n[4])? {
                    true => Some([long(n[5])?, long(n[6])?]),
                    false => None,
                },
            },
            2 => Act::Below {
                w,
                above: window(n[2])?,
                later: window(n[3])?,
            },
            3 => Act::Show {
                w,
                maximised: yes(n[2])?,
            },
            4 => Act::PutBack {
                w,
                maximised: yes(n[2])?,
                normal: [far(n[3])?, far(n[4])?, far(n[5])?, far(n[6])?],
            },
            _ => return None,
        })
    }
}
