//! The small window that asks for the name of a view.

use std::ptr::null;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use fractalwm::saved::MAX_NAME;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::dialog::{self, BUTTON, EDIT, LABEL, Part};
use crate::win::wide;

/// Tells the main window that `answer` has a name.
pub const MESSAGE: u32 = WM_APP + 3;

const NAME: i32 = 10;
static ANSWER: Mutex<Option<String>> = Mutex::new(None);
static IS_OPEN: AtomicBool = AtomicBool::new(false);
static OWNER: AtomicIsize = AtomicIsize::new(0);

/// Ask for a name, without holding up the windows. False when the question is open already.
pub fn name(owner: HWND, first: String) -> bool {
    if IS_OPEN.swap(true, Ordering::Relaxed) {
        return false;
    }
    OWNER.store(owner as isize, Ordering::Relaxed);
    std::thread::spawn(move || {
        let template = template();
        let first = wide(&first);
        unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                std::ptr::null_mut(),
                Some(on_message),
                first.as_ptr() as LPARAM,
            )
        };
        IS_OPEN.store(false, Ordering::Relaxed);
    });
    true
}

pub fn answer() -> Option<String> {
    ANSWER.lock().ok()?.take()
}

fn template() -> Vec<u32> {
    let button = WS_TABSTOP;
    let parts = [
        (0, [8, 9, 24, 8], 0xffff, LABEL, "&Name:"),
        (
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            [34, 7, 158, 13],
            NAME as u16,
            EDIT,
            "",
        ),
        (
            button | BS_DEFPUSHBUTTON as u32,
            [88, 28, 50, 14],
            IDOK as u16,
            BUTTON,
            "Save view",
        ),
        (button, [142, 28, 50, 14], IDCANCEL as u16, BUTTON, "Cancel"),
    ];
    let parts = parts.map(|(style, place, id, kind, text)| Part {
        style,
        place,
        id,
        kind,
        text: text.into(),
    });
    dialog::template("Save this view", [200, 49], &parts)
}

unsafe extern "system" fn on_message(w: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if let Some(brush) = dialog::colours(message, wp) {
        return brush;
    }
    unsafe {
        let field = GetDlgItem(w, NAME);
        match message {
            WM_INITDIALOG => {
                dialog::dress(w);
                SendMessageW(field, EM_LIMITTEXT, MAX_NAME, 0);
                SetWindowTextW(field, lp as *const u16);
                SendMessageW(field, EM_SETSEL, 0, -1);
                SetForegroundWindow(w);
                SetFocus(field);
                // The focus is set already.
                0
            }
            WM_COMMAND => {
                let (part, what) = ((wp & 0xffff) as i32, (wp >> 16) as u32);
                match part {
                    NAME if what == EN_CHANGE => {
                        let is_named = !text(field).trim().is_empty();
                        EnableWindow(GetDlgItem(w, IDOK), is_named as i32);
                    }
                    IDOK => {
                        if let Ok(mut answer) = ANSWER.lock() {
                            *answer = Some(text(field));
                        }
                        // Before the question closes, so that it comes before what the user does next.
                        let owner = OWNER.load(Ordering::Relaxed) as HWND;
                        PostMessageW(owner, MESSAGE, 0, 0);
                        EndDialog(w, IDOK as isize);
                    }
                    IDCANCEL => {
                        EndDialog(w, IDCANCEL as isize);
                    }
                    _ => return 0,
                }
                1
            }
            _ => 0,
        }
    }
}

fn text(field: HWND) -> String {
    let mut buffer = [0u16; 2 * MAX_NAME + 1];
    let n = unsafe { GetWindowTextW(field, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}
