//! The backdrop. It covers the work area, sits below the windows that are in use and above the
//! ones that are not, and shows live pictures of those on top of the user's own wallpaper.
//!
//! No window is ever hidden by a call, only covered. If fractalWM dies the backdrop goes with it
//! and every window is still there. Only the Desktop on its own goes without it.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use fractalwm::layout::{Rect, WindowId};
use fractalwm::paint::{Canvas, icon_colour};
use fractalwm::scene::close_button;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::SystemParametersInfoForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::events::{self, Event};
use crate::win::{self, from_rect, hwnd, to_rect, wide};

const CLASS: &str = "fractalWM.Backdrop";
/// The font with the icons that Windows 11 uses itself.
const ICONS: &str = "Segoe Fluent Icons";
/// The height of a line of text, before display scaling.
const LINE: f64 = 16.0;

/// The pointer to show over the backdrop, one of the `IDC_` constants. Null is the arrow.
static POINTER: AtomicPtr<u16> = AtomicPtr::new(null_mut());
/// We are moving the backdrop up or down between the other windows.
static STACKING: AtomicBool = AtomicBool::new(false);

/// Something drawn on the backdrop that is not a picture of a window.
pub enum Mark<'a> {
    /// Where a dragged window will land.
    Slot(Rect),
    /// The picture under the pointer.
    Hover(Rect),
    /// A window that is too small to recognise.
    Icon(Rect, &'a Icon, String),
    /// What a row of tabs is drawn on.
    Strip(Rect),
    Tab {
        place: Rect,
        icon: &'a Icon,
        title: String,
        is_front: bool,
        is_hovered: bool,
        /// The pointer is on its close button.
        is_closing: bool,
        /// Windows does not let us close one that runs as administrator.
        can_close: bool,
    },
}

/// The colours of a row of tabs, close to those Windows uses in its own apps.
struct Colours {
    strip: u32,
    front: u32,
    hover: u32,
    text: u32,
    /// For the tabs in the back.
    quiet: u32,
    /// Behind a close button that the pointer is on.
    button: u32,
}

const LIGHT: Colours = Colours {
    strip: 0xe8e8e8,
    front: 0xffffff,
    hover: 0xf2f2f2,
    text: 0x1b1b1b,
    quiet: 0x4a4a4a,
    button: 0xdadada,
};
const DARK: Colours = Colours {
    strip: 0x202020,
    front: 0x3a3a3a,
    hover: 0x2d2d2d,
    text: 0xffffff,
    quiet: 0xc8c8c8,
    button: 0x555555,
};

pub struct Icon {
    pixels: Vec<u32>,
    size: usize,
    colour: u32,
}

pub struct Stage {
    window: HWND,
    marks: HWND,
    area: Rect,
    wallpaper: isize,
    pictures: Vec<(WindowId, isize)>,
    canvas: Canvas,
    has_marks: bool,
    name: HWND,
}

impl Stage {
    pub fn new(area: Rect) -> Self {
        unsafe {
            let instance = GetModuleHandleW(null());
            let name = wide(CLASS);
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(on_message),
                hInstance: instance,
                hbrBackground: GetStockObject(BLACK_BRUSH),
                lpszClassName: name.as_ptr(),
                ..zeroed()
            };
            RegisterClassW(&class);
            // Chromium apps stop drawing when a normal window covers them, and leave tool windows
            // out of that check. Being one is what keeps their pictures live.
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let make = |ex, title| {
                let (class, title) = (name.as_ptr(), wide(title));
                let none = null_mut();
                CreateWindowExW(
                    ex,
                    class,
                    title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    none,
                    none,
                    instance,
                    null(),
                )
            };
            let window = make(ex, "fractalWM");
            // Not owned by the backdrop. Windows moves owned windows along by itself, and when both
            // went above everything it left the backdrop behind now and then.
            let marks = make(ex | WS_EX_LAYERED | WS_EX_TRANSPARENT, "fractalWM outlines");
            let mut stage = Stage {
                window,
                marks,
                area,
                wallpaper: 0,
                pictures: Vec::new(),
                canvas: Canvas::new(0, 0),
                has_marks: false,
                name: make_name(window),
            };
            stage.set_area(area);
            stage
        }
    }

    pub fn id(&self) -> WindowId {
        self.window as WindowId
    }

    pub fn owns(&self, w: WindowId) -> bool {
        w == self.window as WindowId || w == self.marks as WindowId
    }

    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window) != 0 }
    }

    pub fn set_area(&mut self, area: Rect) {
        self.area = area;
        self.canvas = Canvas::new(area.w as usize, area.h as usize);
        let r = to_rect(area);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            for window in [self.window, self.marks] {
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                SetWindowPos(window, null_mut(), r.left, r.top, w, h, flags);
            }
        }
        self.show_wallpaper();
    }

    /// The desktop itself is a window, so its picture is the wallpaper and icons, always current.
    /// Explorer makes a new one when it restarts.
    pub fn show_wallpaper(&mut self) {
        unsafe {
            let desktop = hwnd(win::desktop());
            let mut picture = 0;
            if desktop.is_null() || DwmRegisterThumbnail(self.window, desktop, &mut picture) < 0 {
                return;
            }
            let mut r = zeroed();
            GetWindowRect(desktop, &mut r);
            let origin = from_rect(r);
            let part = Rect {
                x: self.area.x - origin.x,
                y: self.area.y - origin.y,
                ..self.area
            };
            let whole = Rect {
                x: 0.0,
                y: 0.0,
                ..self.area
            };
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE,
                rcDestination: to_rect(whole),
                rcSource: to_rect(part),
                fVisible: 1,
                ..zeroed()
            };
            DwmUpdateThumbnailProperties(picture, &properties);
            DwmUnregisterThumbnail(std::mem::replace(&mut self.wallpaper, picture));
        }
    }

    /// Show pictures of these windows and no others, the last one on top.
    pub fn show_pictures(&mut self, places: &[(WindowId, Rect)]) {
        let old = std::mem::take(&mut self.pictures);
        for &(w, r) in places {
            let mut picture = 0;
            if unsafe { DwmRegisterThumbnail(self.window, hwnd(w), &mut picture) } >= 0 {
                self.pictures.push((w, picture));
                self.move_picture(w, r);
            }
        }
        // The new ones are in place before the old ones go, so nothing blinks.
        for (_, picture) in old {
            unsafe { DwmUnregisterThumbnail(picture) };
        }
    }

    pub fn move_picture(&self, w: WindowId, to: Rect) {
        let Some((_, picture)) = self.pictures.iter().find(|(p, _)| *p == w) else {
            return;
        };
        let to = Rect {
            x: to.x - self.area.x,
            y: to.y - self.area.y,
            ..to
        };
        unsafe {
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: to_rect(to),
                opacity: 255,
                fVisible: 1,
                ..zeroed()
            };
            DwmUpdateThumbnailProperties(*picture, &properties);
        }
    }

    /// Put the backdrop directly below `above`, or at one of the `HWND_` positions, and show it.
    /// The outlines go in between.
    pub fn show_below(&self, above: WindowId) {
        self.outlines_below(above);
        self.show();
    }

    /// Put only the outlines there, and return their window. Whatever goes below it now is below
    /// the backdrop after `show`.
    pub fn outlines_below(&self, above: WindowId) -> WindowId {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        STACKING.store(true, Ordering::Relaxed);
        unsafe {
            // Windows refuses a place below a window that runs as administrator. The backdrop would
            // stay on top of everything then. Everything that is in use is above the bottom too.
            if SetWindowPos(self.marks, hwnd(above), 0, 0, 0, 0, flags) == 0 {
                SetWindowPos(self.marks, HWND_BOTTOM, 0, 0, 0, 0, flags);
            }
        }
        STACKING.store(false, Ordering::Relaxed);
        self.marks as WindowId
    }

    /// Show the backdrop directly below the outlines.
    pub fn show(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        STACKING.store(true, Ordering::Relaxed);
        unsafe { SetWindowPos(self.window, self.marks, 0, 0, 0, 0, flags) };
        STACKING.store(false, Ordering::Relaxed);
    }

    pub fn hide(&mut self) {
        unsafe {
            ShowWindow(self.marks, SW_HIDE);
            ShowWindow(self.window, SW_HIDE);
        }
        self.has_marks = false;
        self.show_pictures(&[]);
    }

    pub fn draw(&mut self, marks: &[Mark], accent: u32, dpi: f64) {
        if marks.is_empty() && !self.has_marks {
            return;
        }
        self.canvas.clear();
        let radius = 8.0 * dpi;
        let colours = if win::is_light() { LIGHT } else { DARK };
        let local = |r: &Rect| Rect {
            x: r.x - self.area.x,
            y: r.y - self.area.y,
            ..*r
        };
        for mark in marks {
            match mark {
                Mark::Slot(r) => {
                    self.canvas.fill(local(r), radius, accent, 0.25);
                    self.canvas.outline(local(r), radius, 2.0 * dpi, accent);
                }
                Mark::Hover(r) => self.canvas.outline(local(r), radius, 3.0 * dpi, accent),
                Mark::Icon(r, icon, title) => {
                    let (r, size) = (local(r), icon.size as f64);
                    self.canvas.fill(r, radius, icon.colour, 1.0);
                    let ((x, y), space) = (r.center(), 6.0 * dpi);
                    let line = LINE * dpi;
                    let (w, h) = (r.w - 2.0 * space, r.h - 4.0 * space - size);
                    let lines = (h / line).floor().min(3.0);
                    // A tile that is low has its name beside the icon.
                    let (beside, room) = (r.w - 5.0 * space - size, r.h - 2.0 * space);
                    let rows = (room / line).floor().min(3.0);
                    if lines < 1.0 && rows >= 1.0 && beside >= 48.0 * dpi {
                        let at = (r.x + 2.0 * space + size / 2.0, y);
                        self.canvas.picture(&icon.pixels, icon.size, at);
                        let (w, h) = (beside as i32, (rows * line).ceil() as i32);
                        let how = DT_WORDBREAK | DT_EDITCONTROL;
                        let cover = words(title, w, h, dpi, how, None);
                        let last = cover.iter().rposition(|o| *o > 0).unwrap_or(0) / w as usize;
                        // Whole lines, so that letters with a tail don't move the name.
                        let used = (last as f64 / line).ceil() * line;
                        let at = (r.x + 3.0 * space + size, y - used / 2.0);
                        self.canvas.mask(&cover, w as usize, at, 0xffffff);
                        continue;
                    }
                    // Some tiles are too small for words. Their name shows under the pointer.
                    if lines < 1.0 || w < 48.0 * dpi {
                        self.canvas.picture(&icon.pixels, icon.size, (x, y));
                        continue;
                    }
                    let how = DT_WORDBREAK | DT_EDITCONTROL | DT_CENTER;
                    let (w, h) = (w as i32, (lines * line).ceil() as i32);
                    let cover = words(title, w, h, dpi, how, None);
                    let used = cover.iter().rposition(|o| *o > 0).unwrap_or(0) / w as usize;
                    let top = y - (size + space + used as f64) / 2.0;
                    let at = (x, top + size / 2.0);
                    self.canvas.picture(&icon.pixels, icon.size, at);
                    let at = (r.x + space, top + size + space);
                    self.canvas.mask(&cover, w as usize, at, 0xffffff);
                }
                Mark::Strip(r) => self.canvas.fill(local(r), radius, colours.strip, 1.0),
                Mark::Tab {
                    place,
                    icon,
                    title,
                    is_front,
                    is_hovered,
                    is_closing,
                    can_close,
                } => {
                    let button = close_button(local(place), dpi);
                    let button = button.filter(|_| *can_close && (*is_front || *is_hovered));
                    let r = local(place).inset(3.0 * dpi);
                    if *is_front || *is_hovered {
                        let colour = if *is_front {
                            colours.front
                        } else {
                            colours.hover
                        };
                        self.canvas.fill(r, radius - 3.0 * dpi, colour, 1.0);
                    }
                    let (size, space) = (icon.size as f64, 8.0 * dpi);
                    // A tab with no room for words is only an icon.
                    let from = r.x + space + size + space;
                    let end = button.map_or(r.right() - space, |b| b.x - space / 2.0);
                    let width = end - from;
                    let (x, y) = r.center();
                    if width < 24.0 * dpi {
                        self.canvas.picture(&icon.pixels, icon.size, (x, y));
                        continue;
                    }
                    let at = (r.x + space + size / 2.0, y);
                    self.canvas.picture(&icon.pixels, icon.size, at);
                    let colour = if *is_front {
                        colours.text
                    } else {
                        colours.quiet
                    };
                    let (w, h) = (width as i32, r.h as i32);
                    let line = DT_SINGLELINE | DT_VCENTER;
                    let cover = words(title, w, h, dpi, line, None);
                    self.canvas.mask(&cover, w as usize, (from, r.y), colour);
                    let Some(b) = button else { continue };
                    if *is_closing {
                        self.canvas.fill(b, 4.0 * dpi, colours.button, 1.0);
                    }
                    let (w, h) = (b.w as i32, b.h as i32);
                    let (icon, line) = (Some((ICONS, 10.0)), line | DT_CENTER);
                    let cover = words("\u{e8bb}", w, h, dpi, line, icon);
                    self.canvas.mask(&cover, w as usize, (b.x, b.y), colour);
                }
            }
        }
        self.has_marks = !marks.is_empty();
        self.present();
        unsafe {
            let show = if self.has_marks {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW
            };
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | show;
            SetWindowPos(self.marks, null_mut(), 0, 0, 0, 0, flags);
        }
    }

    fn present(&self) {
        let (w, h) = (self.canvas.w as i32, self.canvas.h as i32);
        with_bitmap(w, h, |dc, pixels| unsafe {
            pixels.copy_from_slice(&self.canvas.pixels);
            let (size, from) = (SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let screen = null_mut();
            UpdateLayeredWindow(
                self.marks,
                screen,
                null(),
                &size,
                dc,
                &from,
                0,
                &blend,
                ULW_ALPHA,
            );
        });
    }

    /// Show a name below the pointer, in the little window that Windows has for that.
    pub fn show_name(&self, name: Option<&str>, dpi: f64) {
        let text = wide(name.unwrap_or_default());
        unsafe {
            let info = about(self.window, &text);
            let tool = (&raw const info) as LPARAM;
            if name.is_some() {
                let theme = if win::is_light() {
                    "Explorer"
                } else {
                    "DarkMode_Explorer"
                };
                SetWindowTheme(self.name, wide(theme).as_ptr(), null());
                let (x, y) = win::cursor();
                let (x, y) = (x as i32, (y + 20.0 * dpi) as i32);
                let at = (x & 0xffff) | y << 16;
                SendMessageW(self.name, TTM_SETMAXTIPWIDTH, 0, (400.0 * dpi) as LPARAM);
                SendMessageW(self.name, TTM_UPDATETIPTEXTW, 0, tool);
                SendMessageW(self.name, TTM_TRACKPOSITION, 0, at as LPARAM);
            }
            SendMessageW(self.name, TTM_TRACKACTIVATE, name.is_some() as usize, tool);
        }
    }

    /// Keep getting mouse moves while a button is down, even outside the backdrop.
    pub fn capture(&self, on: bool) {
        unsafe {
            if on {
                SetCapture(self.window);
            } else {
                ReleaseCapture();
            }
        }
    }
}

/// For a monitor that is unplugged.
impl Drop for Stage {
    fn drop(&mut self) {
        self.show_pictures(&[]);
        unsafe {
            DwmUnregisterThumbnail(self.wallpaper);
            DestroyWindow(self.name);
            DestroyWindow(self.marks);
            DestroyWindow(self.window);
        }
    }
}

pub fn set_pointer(pointer: windows_sys::core::PCWSTR) {
    if POINTER
        .swap(pointer.cast_mut(), Ordering::Relaxed)
        .cast_const()
        != pointer
    {
        unsafe { SetCursor(LoadCursorW(null_mut(), pointer)) };
    }
}

/// Run `f` with a transparent bitmap to draw on. Its rows start at the top.
fn with_bitmap(w: i32, h: i32, f: impl FnOnce(HDC, &mut [u32])) {
    unsafe {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..zeroed()
        };
        let mut bits: *mut c_void = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bitmap.is_null() {
            let before = SelectObject(dc, bitmap);
            // SAFETY: Windows made this buffer for exactly w * h pixels of 32 bits.
            f(
                dc,
                std::slice::from_raw_parts_mut(bits.cast(), (w * h) as usize),
            );
            SelectObject(dc, before);
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
    }
}

/// A name that `show_name` shows, as Windows wants it described.
fn about(window: HWND, text: &[u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK,
        hwnd: window,
        uId: 1,
        lpszText: text.as_ptr().cast_mut(),
        ..unsafe { zeroed() }
    }
}

fn make_name(window: HWND) -> HWND {
    unsafe {
        let kinds = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES,
        };
        InitCommonControlsEx(&kinds);
        let (none, style) = (null_mut(), WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX);
        let (ex, class) = (WS_EX_TOPMOST, TOOLTIPS_CLASSW);
        let name = CreateWindowExW(
            ex,
            class,
            null(),
            style,
            0,
            0,
            0,
            0,
            none,
            none,
            none,
            null(),
        );
        let info = about(window, &[0]);
        SendMessageW(name, TTM_ADDTOOLW, 0, (&raw const info) as LPARAM);
        name
    }
}

/// Text as the opacity of each pixel, in the font of Windows' own menus or in another one with its
/// size. `how` has the `DT_` constants for where it goes.
fn words(text: &str, w: i32, h: i32, dpi: f64, how: u32, face: Option<(&str, f64)>) -> Vec<u8> {
    let mut out = Vec::new();
    with_bitmap(w, h, |dc, pixels| {
        unsafe {
            let mut metrics: NONCLIENTMETRICSW = zeroed();
            let size = size_of::<NONCLIENTMETRICSW>() as u32;
            metrics.cbSize = size;
            let (what, scale, dpi) = (SPI_GETNONCLIENTMETRICS, dpi, (96.0 * dpi) as u32);
            SystemParametersInfoForDpi(what, size, (&raw mut metrics).cast(), 0, dpi);
            // The other kind of smoothing is in colour, which needs to know what is behind it.
            let mut font = metrics.lfMenuFont;
            font.lfQuality = ANTIALIASED_QUALITY;
            if let Some((name, size)) = face {
                font.lfHeight = -(size * scale).round() as i32;
                font.lfFaceName = [0; 32];
                let name = name.encode_utf16();
                font.lfFaceName
                    .iter_mut()
                    .zip(name)
                    .for_each(|(to, c)| *to = c);
            }
            let font = CreateFontIndirectW(&font);
            let before = SelectObject(dc, font);
            SetTextColor(dc, 0xff_ffff);
            SetBkMode(dc, TRANSPARENT as i32);
            let mut r = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let how = how | DT_END_ELLIPSIS | DT_NOPREFIX;
            DrawTextW(dc, wide(text).as_ptr(), -1, &mut r, how);
            GdiFlush();
            SelectObject(dc, before);
            DeleteObject(font);
        }
        out = pixels.iter().map(|p| *p as u8).collect();
    });
    out
}

impl Icon {
    /// The icon of a window, `size` pixels wide.
    pub fn of(w: WindowId, size: f64) -> Self {
        let size = size.round() as i32;
        let mut pixels = Vec::new();
        with_bitmap(size, size, |dc, drawn| {
            unsafe {
                DrawIconEx(
                    dc,
                    0,
                    0,
                    icon_handle(w, size),
                    size,
                    size,
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
                GdiFlush();
            }
            pixels = drawn.to_vec();
        });
        // Old icons have no transparency of their own, and Windows leaves it at zero.
        if pixels.iter().all(|p| p >> 24 == 0) {
            pixels
                .iter_mut()
                .filter(|p| **p != 0)
                .for_each(|p| *p |= 0xff00_0000);
        }
        let colour = icon_colour(&pixels);
        Icon {
            pixels,
            size: size as usize,
            colour,
        }
    }
}

fn icon_handle(w: WindowId, size: i32) -> HICON {
    let (mut kinds, mut indexes) = ([ICON_BIG, ICON_SMALL2], [GCLP_HICON, GCLP_HICONSM]);
    if size <= 24 {
        kinds.reverse();
        indexes.reverse();
    }
    unsafe {
        let mut icon = 0usize;
        for kind in kinds {
            let flags = SMTO_ABORTIFHUNG;
            SendMessageTimeoutW(hwnd(w), WM_GETICON, kind as usize, 0, flags, 50, &mut icon);
            if icon != 0 {
                return icon as HICON;
            }
        }
        for index in indexes {
            icon = GetClassLongPtrW(hwnd(w), index);
            if icon != 0 {
                return icon as HICON;
            }
        }
        LoadIconW(null_mut(), IDI_APPLICATION)
    }
}

unsafe extern "system" fn on_message(w: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: w,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
                events::push(Event::MouseMove);
            }
            WM_MOUSELEAVE => events::push(Event::MouseLeave),
            WM_LBUTTONDOWN => events::push(Event::MouseDown),
            WM_LBUTTONUP => events::push(Event::MouseUp),
            // A drag that goes on over the backdrop of another monitor is not lost.
            WM_CAPTURECHANGED if win::class(lp) == CLASS => {}
            WM_CAPTURECHANGED => events::push(Event::MouseLost),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => events::push(Event::MiddleDown),
            WM_MBUTTONUP => events::push(Event::MiddleUp),
            WM_LBUTTONDBLCLK => events::push(Event::DoubleClick),
            // Windows raises the window that gets the keyboard or a click. The backdrop belongs
            // below the windows in use, and right below its own outlines.
            WM_WINDOWPOSCHANGING if !STACKING.load(Ordering::Relaxed) => {
                // SAFETY: for this message, `lp` points to a WINDOWPOS.
                (*(lp as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                ReleaseCapture();
            }
            WM_SETCURSOR => {
                let pointer = POINTER.load(Ordering::Relaxed).cast_const();
                let pointer = if pointer.is_null() {
                    IDC_ARROW
                } else {
                    pointer
                };
                SetCursor(LoadCursorW(null_mut(), pointer));
                return 1;
            }
            // Alt+F4 on the backdrop must not close it.
            WM_CLOSE => {}
            _ => return DefWindowProcW(w, message, wp, lp),
        }
        0
    }
}
