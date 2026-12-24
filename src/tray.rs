//! The icon by the clock, its menu, and the notices it shows.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use fractalwm::layout::Rect;
use fractalwm::paint::Canvas;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::events::Command;
use crate::win::wide;

pub const MESSAGE: u32 = WM_APP + 1;

const MENU: [Option<(&str, Command)>; 11] = [
    Some(("Show everything\tCtrl+Alt+Space", Command::Everything)),
    Some(("This window on its own\tCtrl+Alt+Enter", Command::Focused)),
    Some(("Back\tCtrl+Alt+[", Command::Back)),
    Some(("Forward\tCtrl+Alt+]", Command::Forward)),
    None,
    Some(("Float all windows", Command::FloatAll)),
    Some(("Keyboard shortcuts", Command::Shortcuts)),
    None,
    Some(("Restart as administrator", Command::Elevate)),
    None,
    Some(("Quit FractalWM", Command::Quit)),
];

pub struct Tray {
    owner: HWND,
    icon: HICON,
}

impl Tray {
    pub fn new(owner: HWND) -> Self {
        let tray = Tray {
            owner,
            icon: draw_icon(),
        };
        tray.add();
        tray
    }

    /// Also needed again when Explorer restarts, which empties the tray.
    pub fn add(&self) {
        let mut data = self.data(NIF_ICON | NIF_MESSAGE | NIF_TIP);
        copy("FractalWM", &mut data.szTip);
        unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    }

    pub fn notice(&self, title: &str, text: &str) {
        let mut data = self.data(NIF_INFO);
        copy(title, &mut data.szInfoTitle);
        copy(text, &mut data.szInfo);
        data.dwInfoFlags = NIIF_INFO;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    fn data(&self, flags: u32) -> NOTIFYICONDATAW {
        let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.owner;
        data.uID = 1;
        data.uFlags = flags;
        data.uCallbackMessage = MESSAGE;
        data.hIcon = self.icon;
        data
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data(0));
            DestroyIcon(self.icon);
        }
    }
}

fn copy(text: &str, into: &mut [u16]) {
    let last = into.len() - 1;
    for (to, from) in into[..last].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

/// Show the menu at the pointer and wait for a choice.
pub fn menu(owner: HWND) -> Option<Command> {
    unsafe {
        let menu = CreatePopupMenu();
        for (i, item) in MENU.iter().enumerate() {
            match item {
                Some((text, command)) => {
                    let useless = *command == Command::Elevate && IsUserAnAdmin() != 0;
                    let flags = if useless { MF_GRAYED } else { MF_STRING };
                    AppendMenuW(menu, flags, i + 1, wide(text).as_ptr())
                }
                None => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
            };
        }
        let mut p = zeroed();
        GetCursorPos(&mut p);
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(owner);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, p.x, p.y, 0, owner, null());
        DestroyMenu(menu);
        MENU.get((picked as usize).checked_sub(1)?)?
            .map(|(_, command)| command)
    }
}

/// A square split in half, with one half split again.
fn draw_icon() -> HICON {
    const SIZE: i32 = 32;
    let mut c = Canvas::new(SIZE as usize, SIZE as usize);
    let parts = [
        (3.0, 3.0, 12.0, 26.0),
        (17.0, 3.0, 12.0, 12.0),
        (17.0, 17.0, 5.0, 12.0),
        (24.0, 17.0, 5.0, 12.0),
    ];
    for (x, y, w, h) in parts {
        // White with a dark rim shows up on both light and dark taskbars.
        c.fill(Rect { x, y, w, h }.inset(-1.0), 2.5, 0x20302c, 1.0);
        c.fill(Rect { x, y, w, h }, 1.5, 0xffffff, 1.0);
    }
    unsafe {
        let colour = CreateBitmap(SIZE, SIZE, 1, 32, c.pixels.as_ptr().cast());
        let mask = CreateBitmap(SIZE, SIZE, 1, 1, null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: colour,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(colour);
        DeleteObject(mask);
        if icon.is_null() {
            LoadIconW(null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}
