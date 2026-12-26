//! The window that lists the shortcuts.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, FW_SEMIBOLD, GetObjectW, LOGFONTW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::dialog::{self, LABEL, Part};
use crate::keys;
use crate::win::wide;

/// Show an & as it is. From Windows' own list of label styles.
const SS_NOPREFIX: u32 = 0x80;
const TITLE: &str = "Keyboard shortcuts";
const MOUSE: [(&str, &str); 8] = [
    ("Alt+scroll", "Zoom in and out"),
    ("Drag a window to an edge", "Dock it"),
    (
        "Drag a window to the middle of another",
        "Share its place, as tabs",
    ),
    ("Drag a tab along its row", "Move it"),
    ("Drag a tab out of its row", "Take the window out"),
    ("Middle-click a tab", "Close its window"),
    ("Maximise a docked window", "Show it on its own"),
    ("Double-click the desktop", "Show it on its own"),
];

/// In the units of a dialog.
const EDGE: i16 = 12;
const ROW: i16 = 12;
/// Where the second column starts, and how wide it is.
const COLUMN: (i16, i16) = (158, 142);
const HEADING: u16 = 10;

static IS_OPEN: AtomicBool = AtomicBool::new(false);

/// Show the list, without holding up the windows.
pub fn show() {
    if IS_OPEN.swap(true, Ordering::Relaxed) {
        unsafe { SetForegroundWindow(FindWindowW(null(), wide(TITLE).as_ptr())) };
        return;
    }
    let keys = keys::list();
    std::thread::spawn(move || {
        let mut parts = Vec::new();
        let mut y = EDGE - 2;
        let mut add = |x, y, w, id, text: &str| {
            parts.push(Part {
                style: SS_NOPREFIX,
                place: [x, y, w, 9],
                id,
                kind: LABEL,
                text: text.into(),
            });
        };
        let mouse = MOUSE.map(|(how, what)| (how.to_string(), what.to_string()));
        for (heading, rows) in [("Keyboard", keys.as_slice()), ("Mouse", &mouse)] {
            add(EDGE, y, COLUMN.0, HEADING, heading);
            y += ROW + 1;
            for (how, what) in rows {
                add(EDGE, y, COLUMN.0 - EDGE, 0xffff, how);
                add(COLUMN.0, y, COLUMN.1, 0xffff, what);
                y += ROW;
            }
            y += ROW / 2;
        }
        let size = [COLUMN.0 + COLUMN.1 + EDGE, y];
        let template = dialog::template(TITLE, size, &parts);
        unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                null_mut(),
                Some(on_message),
                0,
            )
        };
        IS_OPEN.store(false, Ordering::Relaxed);
    });
}

unsafe extern "system" fn on_message(w: HWND, message: u32, wp: WPARAM, _: LPARAM) -> isize {
    if let Some(brush) = dialog::colours(message, wp) {
        return brush;
    }
    unsafe {
        match message {
            WM_INITDIALOG => {
                dialog::dress(w);
                let mut font: LOGFONTW = std::mem::zeroed();
                let of = SendMessageW(w, WM_GETFONT, 0, 0);
                let size = size_of::<LOGFONTW>() as i32;
                GetObjectW(of as _, size, (&raw mut font).cast());
                font.lfWeight = FW_SEMIBOLD as i32;
                let font = CreateFontIndirectW(&font);
                SetWindowLongPtrW(w, GWLP_USERDATA, font as isize);
                let mut part = GetWindow(w, GW_CHILD);
                while !part.is_null() {
                    if GetDlgCtrlID(part) == HEADING as i32 {
                        SendMessageW(part, WM_SETFONT, font as usize, 0);
                    }
                    part = GetWindow(part, GW_HWNDNEXT);
                }
                SetForegroundWindow(w);
                1
            }
            // Esc, Enter and the close button.
            WM_COMMAND if [IDOK, IDCANCEL].contains(&((wp & 0xffff) as i32)) => {
                EndDialog(w, 0);
                1
            }
            WM_DESTROY => {
                DeleteObject(GetWindowLongPtrW(w, GWLP_USERDATA) as _);
                0
            }
            _ => 0,
        }
    }
}
