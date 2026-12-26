//! The icon by the clock, its menu, and the notices it shows.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use fractalwm::layout::Rect;
use fractalwm::paint::Canvas;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::events::Command;
use crate::update::{self, Next};
use crate::win::wide;
use crate::{keys, reach, startup};

pub const MESSAGE: u32 = WM_APP + 1;

const MENU: [Option<(&str, Command)>; 11] = [
    Some(("Show everything", Command::Everything)),
    Some(("This window on its own", Command::Focused)),
    Some(("Back", Command::Back)),
    Some(("Forward", Command::Forward)),
    None,
    Some(("Float all windows", Command::FloatAll)),
    Some(("Keyboard shortcuts", Command::Shortcuts)),
    Some(("Start when I sign in", Command::SignIn)),
    Some(("Dock administrator windows", Command::Administrator)),
    None,
    Some(("Quit fractalWM", Command::Quit)),
];
/// Where in the menu the saved views go.
const VIEWS_AT: usize = 4;
/// The numbers of what is in there start here: to go to a view, to remove one, to save one.
const VIEW: usize = 1000;
const FORGET: usize = 2000;
const NAME: usize = 3000;
/// To install the next version.
const UPDATE: usize = 4000;

/// The last notice was about a new version, and a click on it installs that.
static IS_ABOUT_UPDATE: AtomicBool = AtomicBool::new(false);

pub fn is_about_update() -> bool {
    IS_ABOUT_UPDATE.load(Ordering::Relaxed)
}

/// A saved view in the menu.
pub struct ViewItem {
    pub name: String,
    /// Its windows are open, so there is something to go to.
    pub shows: bool,
    pub key: Option<String>,
}

pub struct Tray {
    owner: HWND,
    icon: HICON,
}

impl Tray {
    pub fn new(owner: HWND) -> Self {
        let icon = draw_icon();
        Tray { owner, icon }
    }

    /// Show the icon. Also needed again when Explorer restarts, which empties the tray. Returns
    /// whether it is there.
    pub fn add(&self) -> bool {
        let mut data = self.data(NIF_ICON | NIF_MESSAGE | NIF_TIP);
        copy("fractalWM", &mut data.szTip);
        // Windows can give up waiting for an answer although the icon is there.
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0
        }
    }

    pub fn owner(&self) -> HWND {
        self.owner
    }

    pub fn notice(&self, title: &str, text: &str) {
        IS_ABOUT_UPDATE.store(false, Ordering::Relaxed);
        self.show(title, text);
    }

    pub fn notice_update(&self, version: &str) {
        IS_ABOUT_UPDATE.store(true, Ordering::Relaxed);
        let text = "Click here to install it, or do that later from the menu. Your windows keep \
                    their places.";
        self.show(&format!("fractalWM {version} is out"), text);
    }

    fn show(&self, title: &str, text: &str) {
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

/// Show the menu at the pointer, and return the choice. Without anything docked there is no view to
/// save.
pub fn menu(owner: HWND, views: &[ViewItem], is_active: bool) -> Option<Command> {
    unsafe {
        let menu = CreatePopupMenu();
        let next = match update::next() {
            Next::None => None,
            Next::Found(version) => Some((format!("Update to {version}"), MF_STRING)),
            Next::Coming(version) => Some((format!("Downloading {version}..."), MF_GRAYED)),
        };
        if let Some((text, state)) = next {
            AppendMenuW(menu, state, UPDATE, wide(&text).as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        for (i, item) in MENU.iter().enumerate() {
            if i == VIEWS_AT {
                add_views(menu, views, is_active);
            }
            let tick = match item {
                Some((_, Command::SignIn)) if startup::is_on() => MF_CHECKED,
                Some((_, Command::Administrator)) if reach::is_there() => MF_CHECKED,
                _ => MF_UNCHECKED,
            };
            match item {
                Some((text, command)) => {
                    let key = keys::key_of(*command).map(|key| format!("\t{key}"));
                    let text = wide(&(text.to_string() + &key.unwrap_or_default()));
                    // Windows is asking for permission.
                    let waits = *command == Command::Administrator && reach::is_busy();
                    let state = if waits { MF_GRAYED } else { MF_STRING };
                    AppendMenuW(menu, state | tick, i + 1, text.as_ptr())
                }
                None => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
            };
        }
        let mut p = zeroed();
        GetCursorPos(&mut p);
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(owner);
        let how = TPM_RIGHTBUTTON | TPM_RETURNCMD;
        let picked = TrackPopupMenu(menu, how, p.x, p.y, 0, owner, null());
        // This takes the menus inside it along.
        DestroyMenu(menu);
        command(picked as usize)
    }
}

unsafe fn add_views(menu: HMENU, views: &[ViewItem], is_active: bool) {
    let state = |on| if on { MF_STRING } else { MF_STRING | MF_GRAYED };
    // An ampersand would underline the letter after it.
    let plain = |name: &str| name.replace('&', "&&");
    unsafe {
        let (all, remove) = (CreatePopupMenu(), CreatePopupMenu());
        for (i, view) in views.iter().enumerate() {
            let name = plain(&view.name);
            let key = view.key.as_ref().map(|key| format!("\t{key}"));
            let text = wide(&(name.clone() + &key.unwrap_or_default()));
            let on = is_active && view.shows;
            AppendMenuW(all, state(on), VIEW + i, text.as_ptr());
            AppendMenuW(remove, MF_STRING, FORGET + i, wide(&name).as_ptr());
        }
        if !views.is_empty() {
            AppendMenuW(all, MF_SEPARATOR, 0, null());
        }
        let text = wide("Save this view...");
        AppendMenuW(all, state(is_active), NAME, text.as_ptr());
        if views.is_empty() {
            DestroyMenu(remove);
        } else {
            let text = wide("Remove a view");
            AppendMenuW(all, MF_POPUP, remove as usize, text.as_ptr());
        }
        let text = wide("Saved views");
        AppendMenuW(menu, MF_POPUP, all as usize, text.as_ptr());
    }
}

/// What an item of the menu does.
pub fn command(id: usize) -> Option<Command> {
    match id {
        UPDATE => Some(Command::Update),
        NAME => Some(Command::NameView),
        FORGET..NAME => Some(Command::ForgetView(id - FORGET)),
        VIEW..FORGET => Some(Command::View(id - VIEW)),
        _ => MENU.get(id.checked_sub(1)?)?.map(|(_, command)| command),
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
