//! What our own small windows have in common: how to describe one to Windows, and its colours. By
//! itself, Windows leaves the menus and dialogs of a program like this light, also for a user who
//! has dark apps.

use std::mem::transmute;
use std::ptr::{null, null_mut};
use std::sync::LazyLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, HDC, OPAQUE, SetBkColor, SetBkMode, SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::UI::Controls::SetWindowTheme;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::{self, wide};

pub const BUTTON: u16 = 0x80;
pub const EDIT: u16 = 0x81;
pub const LABEL: u16 = 0x82;

/// The same as those of a row of tabs, as 0xBBGGRR.
const DARK: u32 = 0x202020;
const DARK_FIELD: u32 = 0x2d2d2d;
const DARK_TEXT: u32 = 0xffffff;

/// Something in a dialog.
pub struct Part {
    pub style: u32,
    /// Left, top, width and height, in units that follow the size of the font.
    pub place: [i16; 4],
    pub id: u16,
    /// `BUTTON`, `EDIT` or `LABEL`.
    pub kind: u16,
    pub text: String,
}

/// A dialog as Windows wants it described: a header, then each part. Every part starts at a multiple
/// of four bytes.
pub fn template(title: &str, [w, h]: [i16; 2], parts: &[Part]) -> Vec<u32> {
    let mut out: Vec<u16> = Vec::new();
    let long = |out: &mut Vec<u16>, n: u32| out.extend([n as u16, (n >> 16) as u16]);
    let style =
        WS_POPUP | WS_CAPTION | WS_SYSMENU | (DS_SETFONT | DS_MODALFRAME | DS_CENTER) as u32;
    long(&mut out, style);
    long(&mut out, WS_EX_TOPMOST);
    out.extend([parts.len() as u16, 0, 0, w as u16, h as u16, 0, 0]);
    out.extend(wide(title));
    out.push(9);
    out.extend(wide("Segoe UI"));
    for part in parts {
        out.resize(out.len().next_multiple_of(2), 0);
        long(&mut out, part.style | WS_CHILD | WS_VISIBLE);
        long(&mut out, 0);
        out.extend(part.place.map(|n| n as u16));
        out.extend([part.id, 0xffff, part.kind]);
        out.extend(wide(&part.text));
        out.push(0);
    }
    out.resize(out.len().next_multiple_of(2), 0);
    let (pairs, _) = out.as_chunks::<2>();
    let long = |[low, high]: &[u16; 2]| *low as u32 | (*high as u32) << 16;
    pairs.iter().map(long).collect()
}

/// Give a dialog that is about to show the user's colours.
pub fn dress(w: HWND) {
    if win::is_light() {
        return;
    }
    unsafe extern "system" fn each(part: HWND, _: LPARAM) -> i32 {
        let theme = if win::class(part as isize) == "Edit" {
            "DarkMode_CFD"
        } else {
            "DarkMode_Explorer"
        };
        unsafe { SetWindowTheme(part, wide(theme).as_ptr(), null()) };
        1
    }
    let on = 1i32;
    unsafe {
        let what = DWMWA_USE_IMMERSIVE_DARK_MODE as u32;
        DwmSetWindowAttribute(w, what, (&raw const on).cast(), 4);
        EnumChildWindows(w, Some(each), 0);
    }
}

/// The answer to Windows asking a dialog for its colours. None for another message, and for a user
/// with light apps.
pub fn colours(message: u32, wp: WPARAM) -> Option<isize> {
    // Kept for as long as the program runs.
    static BRUSHES: LazyLock<[usize; 2]> =
        LazyLock::new(|| [DARK, DARK_FIELD].map(|c| unsafe { CreateSolidBrush(c) } as usize));
    let is_field = match message {
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => false,
        WM_CTLCOLOREDIT => true,
        _ => return None,
    };
    if win::is_light() {
        return None;
    }
    unsafe {
        let dc = wp as HDC;
        SetTextColor(dc, DARK_TEXT);
        SetBkColor(dc, if is_field { DARK_FIELD } else { DARK });
        SetBkMode(dc, OPAQUE as i32);
    }
    Some(BRUSHES[is_field as usize] as isize)
}

/// Let the menu follow the user's colours, also when those just changed. Windows has no documented
/// way for this. Its own programs and many others use this one, and without it the menu is light.
pub fn follow_colours() {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    const ALLOW_DARK: i32 = 1;
    type Found = unsafe extern "system" fn() -> isize;
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    unsafe {
        let name = wide("uxtheme.dll");
        let library = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return;
        }
        // SAFETY: a number in the place of a name asks for the function with that number. In every
        // Windows 11, which is all that fractalWM runs on, these two have these signatures.
        let set = GetProcAddress(library, SET_PREFERRED_APP_MODE as *const u8);
        let flush = GetProcAddress(library, FLUSH_MENU_THEMES as *const u8);
        if let (Some(set), Some(flush)) = (set, flush) {
            transmute::<Found, SetPreferredAppMode>(set)(ALLOW_DARK);
            transmute::<Found, FlushMenuThemes>(flush)();
        }
    }
}
