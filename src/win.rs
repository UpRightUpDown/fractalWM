//! Calls on windows that belong to other apps. Everything here is in screen pixels.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use fractalwm::layout::{Rect, WindowId};
use fractalwm::saved::{App, Known};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, FILETIME, GetLastError, HWND, LPARAM, POINT, RECT,
};
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MONITORINFOEXW, MonitorFromRect,
    MonitorFromWindow,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
    TokenElevationTypeFull,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::GUID;

use crate::events;

/// The taskbar, and what opens from it for the icons that don't fit.
const TASKBAR_CLASSES: [&str; 4] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForXamlIslands",
];
/// The shell's own windows, which look like app windows to the other checks.
const SHELL_CLASSES: [&str; 7] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
];

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn hwnd(w: WindowId) -> HWND {
    w as HWND
}

pub fn from_rect(r: RECT) -> Rect {
    Rect {
        x: r.left as f64,
        y: r.top as f64,
        w: (r.right - r.left) as f64,
        h: (r.bottom - r.top) as f64,
    }
}

pub fn to_rect(r: Rect) -> RECT {
    RECT {
        left: r.x.round() as i32,
        top: r.y.round() as i32,
        right: r.right().round() as i32,
        bottom: r.bottom().round() as i32,
    }
}

/// A monitor, as Windows has it now.
#[derive(Clone, Debug)]
pub struct Monitor {
    /// The same after a restart, and when it is plugged in again.
    pub name: String,
    pub all: Rect,
    /// The part the taskbar leaves free.
    pub area: Rect,
    /// The display scale, 1.0 at 100%.
    pub dpi: f64,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        unsafe { (*(out as *mut Vec<HMONITOR>)).push(m) };
        1
    }
    #[cfg(debug_assertions)]
    if let Some(monitors) = pretend::monitors() {
        return monitors;
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(each), (&raw mut all) as LPARAM) };
    all.into_iter().filter_map(monitor).collect()
}

fn monitor(m: HMONITOR) -> Option<Monitor> {
    unsafe {
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, (&raw mut info).cast()) == 0 {
            return None;
        }
        let mut device: DISPLAY_DEVICEW = zeroed();
        device.cb = size_of::<DISPLAY_DEVICEW>() as u32;
        let flags = EDD_GET_DEVICE_INTERFACE_NAME;
        let name = info.szDevice.as_ptr();
        let has_name = EnumDisplayDevicesW(name, 0, &mut device, flags) != 0;
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        Some(Monitor {
            name: if has_name {
                text(&device.DeviceID)
            } else {
                text(&info.szDevice)
            },
            all: from_rect(info.monitorInfo.rcMonitor),
            area: from_rect(info.monitorInfo.rcWork),
            dpi: x as f64 / 96.0,
        })
    }
}

/// All of the monitor a place is on, or nearest to, and the part the taskbar leaves free there.
pub fn screen_at(r: RECT) -> (Rect, Rect) {
    unsafe {
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut info);
        (from_rect(info.rcMonitor), from_rect(info.rcWork))
    }
}

/// The same, or a monitor that a test pretends.
pub fn monitor_at(r: RECT) -> (Rect, Rect) {
    #[cfg(debug_assertions)]
    if let Some(monitors) = pretend::monitors() {
        let (x, y) = from_rect(r).center();
        let far = |m: &Monitor| {
            let (near_x, near_y) = m.all.nearest((x, y));
            (x - near_x).hypot(y - near_y)
        };
        let nearest = monitors
            .into_iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)));
        return nearest.map(|m| (m.all, m.area)).expect("at least one");
    }
    screen_at(r)
}

/// The right edge of the rightmost monitor.
pub fn far_right() -> f64 {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN)) as f64 }
}

/// The text in a buffer that Windows filled, up to the zero at its end.
fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0);
    String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
}

/// All of a window, with the invisible borders.
pub fn outer(w: WindowId) -> RECT {
    unsafe {
        let mut r = zeroed();
        GetWindowRect(hwnd(w), &mut r);
        r
    }
}

fn frame(w: WindowId) -> RECT {
    unsafe {
        let mut r: RECT = zeroed();
        let size = size_of::<RECT>() as u32;
        let attribute = DWMWA_EXTENDED_FRAME_BOUNDS as u32;
        if DwmGetWindowAttribute(hwnd(w), attribute, (&raw mut r).cast(), size) < 0 {
            return outer(w);
        }
        r
    }
}

/// The part of a window you can see, without the invisible borders Windows adds for resizing.
pub fn bounds(w: WindowId) -> Rect {
    from_rect(frame(w))
}

/// The same, but surely what it is now. Right after a window changes, Windows can still tell its
/// visible part from before.
pub fn settled_bounds(w: WindowId) -> Rect {
    /// More than any invisible border.
    const BORDER: i32 = 40;
    for _ in 0..8 {
        unsafe { DwmFlush() };
        let (o, f) = (outer(w), frame(w));
        let borders = [
            f.left - o.left,
            f.top - o.top,
            o.right - f.right,
            o.bottom - f.bottom,
        ];
        if borders.iter().all(|b| b.abs() < BORDER) {
            break;
        }
    }
    bounds(w)
}

/// All of a window that is not maximised, when its visible part is `to`.
pub fn around(w: WindowId, to: Rect) -> RECT {
    let (o, f, to) = (outer(w), frame(w), to_rect(to));
    let (mut top, mut thin) = (f.top - o.top, 0);
    if is_maximised(w) {
        // Then all of its frame is off the screen. Otherwise a thin line of that shows, and there
        // is none above the title bar.
        (top, thin) = (0, 1);
    }
    RECT {
        left: to.left - (f.left - o.left - thin).max(0),
        top: to.top - top,
        right: to.right + (o.right - f.right - thin).max(0),
        bottom: to.bottom + (o.bottom - f.bottom - thin).max(0),
    }
}

/// Move a window so that its visible part is `to`. The app does it in its own time.
pub fn place(w: WindowId, to: Rect, resize: bool) {
    // The windows are back by then, and this may be the rest of something that began before.
    if events::has_ended() {
        return;
    }
    let RECT {
        left: x,
        top: y,
        right,
        bottom,
    } = around(w, to);
    let (cx, cy) = (right - x, bottom - y);
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    let flags = if resize { flags } else { flags | SWP_NOSIZE };
    unsafe { SetWindowPos(hwnd(w), null_mut(), x, y, cx, cy, flags) };
}

/// Whether an app is there to do what it is told, or is too busy.
pub fn answers(w: WindowId) -> bool {
    let mut result = 0;
    unsafe { SendMessageTimeoutW(hwnd(w), WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 30, &mut result) != 0 }
}

/// Put a window directly below `above`. An app that is busy gets there later, and by then it
/// belongs below `later`.
pub fn stack_below(w: WindowId, above: WindowId, later: WindowId) {
    unsafe {
        let (above, flags) = if answers(w) {
            (above, 0)
        } else {
            (later, SWP_ASYNCWINDOWPOS)
        };
        // File Explorer stays where it is unless its owner is left out of it.
        let flags = flags | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        SetWindowPos(hwnd(w), hwnd(above), 0, 0, 0, 0, flags);
    }
}

/// Whether this copy has more rights than the user's other programs. When Windows makes no such
/// difference for this user, it does not.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let (mut kind, mut size): (TOKEN_ELEVATION_TYPE, u32) = (0, 0);
        let what = TokenElevationType;
        GetTokenInformation(token, what, (&raw mut kind).cast(), 4, &mut size);
        CloseHandle(token);
        kind == TokenElevationTypeFull
    }
}

/// Windows refuses to let us move windows of apps that run as administrator.
pub fn is_locked(w: WindowId) -> bool {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        SetWindowPos(hwnd(w), null_mut(), 0, 0, 0, 0, flags) == 0
            && GetLastError() == ERROR_ACCESS_DENIED
    }
}

/// Every top-level window, from the top of the stack down.
pub fn stack() -> Vec<WindowId> {
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
        unsafe { (*(out as *mut Vec<WindowId>)).push(w as WindowId) };
        1
    }
    let mut out: Vec<WindowId> = Vec::new();
    unsafe { EnumWindows(Some(each), (&raw mut out) as LPARAM) };
    out
}

pub fn class(w: WindowId) -> String {
    let mut buffer = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd(w), buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

pub fn title(w: WindowId) -> String {
    let mut buffer = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd(w), buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

fn ex_style(w: WindowId) -> u32 {
    unsafe { GetWindowLongPtrW(hwnd(w), GWL_EXSTYLE) as u32 }
}

fn style(w: WindowId) -> u32 {
    unsafe { GetWindowLongPtrW(hwnd(w), GWL_STYLE) as u32 }
}

pub fn process(w: WindowId) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(w), &mut pid) };
    pid
}

/// What tells a window apart from others, also after a restart.
pub fn known(w: WindowId) -> Known {
    let (mut program, mut started) = (String::new(), 0);
    let id = process(w);
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if !handle.is_null() {
            let mut buffer = [0u16; 1024];
            let mut size = buffer.len() as u32;
            if QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) != 0 {
                program = text(&buffer);
            }
            let mut times: [FILETIME; 4] = zeroed();
            let [made, ended, kernel, user] = &mut times;
            GetProcessTimes(handle, made, ended, kernel, user);
            started = (made.dwHighDateTime as u64) << 32 | made.dwLowDateTime as u64;
            CloseHandle(handle);
        }
    }
    Known {
        window: w,
        process: id,
        started,
        day: today(),
        app: App {
            program,
            class: class(w),
            title: title(w),
        },
    }
}

/// Whether a window that was open then never closed.
pub fn is_still_open(k: &Known) -> bool {
    let now = known(k.window);
    (now.process, now.started) == (k.process, k.started) && now.process != 0
}

/// Days since 1970.
pub fn today() -> u32 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |s| (s.as_secs() / 86_400) as u32)
}

pub fn owner(w: WindowId) -> WindowId {
    unsafe { GetWindow(hwnd(w), GW_OWNER) as WindowId }
}

pub fn is_visible(w: WindowId) -> bool {
    unsafe { IsWindowVisible(hwnd(w)) != 0 }
}

pub fn is_minimised(w: WindowId) -> bool {
    unsafe { IsIconic(hwnd(w)) != 0 }
}

pub fn is_maximised(w: WindowId) -> bool {
    unsafe { IsZoomed(hwnd(w)) != 0 }
}

pub fn is_resizable(w: WindowId) -> bool {
    style(w) & WS_THICKFRAME != 0
}

/// Whether it has a button for that. The monitors a test pretends mean nothing to Windows, which
/// would give the window all of the real one.
pub fn can_maximise(w: WindowId) -> bool {
    #[cfg(debug_assertions)]
    if pretend::monitors().is_some() {
        return false;
    }
    style(w) & WS_MAXIMIZEBOX != 0
}

pub fn is_topmost(w: WindowId) -> bool {
    ex_style(w) & WS_EX_TOPMOST != 0
}

pub fn is_shell(w: WindowId) -> bool {
    SHELL_CLASSES.contains(&class(w).as_str())
}

pub fn is_taskbar(w: WindowId) -> bool {
    TASKBAR_CLASSES.contains(&class(w).as_str())
}

/// A video or game that covers the whole monitor, without a title bar.
pub fn is_fullscreen(w: WindowId, all: Rect) -> bool {
    let b = bounds(w);
    style(w) & WS_CAPTION != WS_CAPTION && b.w >= all.w && b.h >= all.h
}

/// Not drawn, although it counts as visible. Store apps and other virtual desktops use this.
pub fn is_cloaked(w: WindowId) -> bool {
    let mut reason = 0u32;
    unsafe {
        DwmGetWindowAttribute(hwnd(w), DWMWA_CLOAKED as u32, (&raw mut reason).cast(), 4);
    }
    reason != 0
}

/// Some apps park windows past the edge of the screen. Those are on no monitor.
fn is_on_a_monitor(w: WindowId) -> bool {
    unsafe { !MonitorFromWindow(hwnd(w), MONITOR_DEFAULTTONULL).is_null() }
}

/// A normal app window, which fractalWM may arrange.
pub fn is_app_window(w: WindowId) -> bool {
    is_app_window_anywhere(w) && is_on_a_monitor(w)
}

/// The same, also past the edge of the screen.
pub fn is_app_window_anywhere(w: WindowId) -> bool {
    is_visible(w)
        && !is_minimised(w)
        && owner(w) == 0
        && ex_style(w) & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST) == 0
        && process(w) != unsafe { GetCurrentProcessId() }
        && !is_cloaked(w)
        && !title(w).is_empty()
        && !is_shell(w)
        && bounds(w).w > 1.0
}

/// The smallest size the app says it allows.
pub fn smallest(w: WindowId) -> (f64, f64) {
    unsafe {
        let mut info: MINMAXINFO = zeroed();
        info.ptMaxTrackSize = POINT {
            x: i32::MAX,
            y: i32::MAX,
        };
        let mut result = 0;
        let (message, flags) = (WM_GETMINMAXINFO, SMTO_ABORTIFHUNG);
        SendMessageTimeoutW(
            hwnd(w),
            message,
            0,
            (&raw mut info) as LPARAM,
            flags,
            50,
            &mut result,
        );
        (info.ptMinTrackSize.x as f64, info.ptMinTrackSize.y as f64)
    }
}

/// Now, on the clock that Windows uses for its events.
pub fn tick() -> u32 {
    unsafe { GetTickCount() }
}

/// Whether the user holds the button that drags right now. Windows tells about the real buttons
/// here, also when the user swapped them.
pub fn is_button_down() -> bool {
    let is_swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let button = if is_swapped { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { GetAsyncKeyState(button as i32) < 0 }
}

pub fn foreground() -> WindowId {
    unsafe { GetForegroundWindow() as WindowId }
}

/// The window that holds the wallpaper and the desktop icons.
pub fn desktop() -> WindowId {
    unsafe { FindWindowW(wide("Progman").as_ptr(), null()) as WindowId }
}

pub fn activate(w: WindowId) {
    unsafe { SetForegroundWindow(hwnd(w)) };
}

/// Take a window out of its maximised state.
pub fn restore(w: WindowId) {
    if events::has_ended() {
        return;
    }
    unsafe { ShowWindowAsync(hwnd(w), SW_SHOWNOACTIVATE) };
}

/// Windows also gives it the keyboard.
pub fn maximise(w: WindowId) {
    if events::has_ended() {
        return;
    }
    unsafe { ShowWindowAsync(hwnd(w), SW_SHOWMAXIMIZED) };
}

/// Ask a window to close, as its own button does. Its app may have a question first, and may bring
/// that to the front.
pub fn close(w: WindowId) {
    unsafe {
        AllowSetForegroundWindow(process(w));
        PostMessageW(hwnd(w), WM_SYSCOMMAND, SC_CLOSE as usize, 0);
    }
}

pub fn cursor() -> (f64, f64) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x as f64, p.y as f64)
}

/// Whether the user's apps are light, which is what Windows does when it was never set.
pub fn is_light() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    unsafe {
        let (kind, out) = (RRF_RT_REG_DWORD, (&raw mut light).cast());
        let (key, name) = (key.as_ptr(), name.as_ptr());
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kind,
            null_mut(),
            out,
            &mut size,
        );
    }
    light != 0
}

/// The colour the user picked in Windows settings, as 0xRRGGBB.
pub fn accent() -> u32 {
    let (mut colour, mut opaque) = (0, 0);
    unsafe { DwmGetColorizationColor(&mut colour, &mut opaque) };
    colour & 0xff_ffff
}

/// What Windows does by itself with a window that the user drags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapping {
    /// The keys, the bar at the top, and dragging a maximised window out by its title bar.
    /// Without this Windows does none of it, whatever the other settings say.
    pub on: bool,
    /// A window dropped at an edge of the screen fills that side.
    pub at_edges: bool,
}

pub fn snapping() -> Snapping {
    let is_on = |what| {
        let mut on = 0i32;
        unsafe { SystemParametersInfoW(what, 0, (&raw mut on).cast(), 0) };
        on != 0
    };
    Snapping {
        on: is_on(SPI_GETWINARRANGING),
        at_edges: is_on(SPI_GETDOCKMOVING),
    }
}

/// Lasts until the user signs out, because it is not written to their settings.
pub fn set_snapping(to: Snapping) {
    for (what, on) in [
        (SPI_SETDOCKMOVING, to.at_edges),
        (SPI_SETWINARRANGING, to.on),
    ] {
        unsafe { SystemParametersInfoW(what, on as u32, null_mut(), 0) };
    }
}

/// Windows' documented way to ask about virtual desktops.
pub struct Desktops {
    manager: Cell<*mut c_void>,
    /// When it was last made.
    made: Cell<Instant>,
}

impl Desktops {
    pub fn new() -> Self {
        unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        Desktops {
            manager: Cell::new(Self::make()),
            made: Cell::new(Instant::now()),
        }
    }

    fn make() -> *mut c_void {
        const CLASS: GUID = GUID::from_u128(0xaa509086_5ca9_4c25_8f95_589d3c07b48a);
        const INTERFACE: GUID = GUID::from_u128(0xa5cd92ff_29be_454c_8d04_d82879fb3f1b);
        let mut manager = null_mut();
        unsafe {
            CoCreateInstance(
                &CLASS,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &INTERFACE,
                &mut manager,
            );
        }
        manager
    }

    /// Ask Windows something. It passes the question on to Explorer, so it takes a new one of these
    /// after that restarts, or when it was not there yet. That can take a while, so it is tried
    /// once a second at most. Returns what Windows returns.
    fn ask(&self, question: impl Fn(*mut c_void) -> i32) -> i32 {
        const SERVER_UNAVAILABLE: i32 = 0x800706ba_u32 as i32;
        const DISCONNECTED: i32 = 0x80010108_u32 as i32;
        let ask = || match self.manager.get() {
            none if none.is_null() => SERVER_UNAVAILABLE,
            manager => question(manager),
        };
        match ask() {
            SERVER_UNAVAILABLE | DISCONNECTED
                if self.made.get().elapsed() >= Duration::from_secs(1) =>
            {
                let old = self.manager.replace(Self::make());
                self.made.set(Instant::now());
                if !old.is_null() {
                    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
                    // SAFETY: Release is the third method of every COM object, and nothing uses
                    // this one after it was replaced.
                    unsafe {
                        let table = *(old as *const *const *const c_void);
                        let release: Release = std::mem::transmute(*table.add(2));
                        release(old);
                    }
                }
                ask()
            }
            result => result,
        }
    }

    /// Whether a window is on the desktop the user is looking at. None when Windows can't say.
    pub fn is_current(&self, w: WindowId) -> Option<bool> {
        #[cfg(debug_assertions)]
        if let Some((is, now)) = pretend::desktop(w) {
            return Some(is.is_none_or(|is| is == now));
        }
        type IsCurrent = unsafe extern "system" fn(*mut c_void, HWND, *mut i32) -> i32;
        let current = Cell::new(1);
        // SAFETY: `manager` is an IVirtualDesktopManager, whose first own method comes after the
        // three of IUnknown and has this signature.
        let result = self.ask(|manager| unsafe {
            let table = *(manager as *const *const *const c_void);
            let method: IsCurrent = std::mem::transmute(*table.add(3));
            method(manager, hwnd(w), current.as_ptr())
        });
        (result >= 0).then_some(current.get() != 0)
    }

    /// The desktop a window is on. None when Windows can't say.
    pub fn id_of(&self, w: WindowId) -> Option<String> {
        #[cfg(debug_assertions)]
        if let Some((is, _)) = pretend::desktop(w) {
            return is;
        }
        type DesktopOf = unsafe extern "system" fn(*mut c_void, HWND, *mut GUID) -> i32;
        let id = Cell::new(GUID::from_u128(0));
        // SAFETY: as above. This is the method after that one.
        let result = self.ask(|manager| unsafe {
            let table = *(manager as *const *const *const c_void);
            let method: DesktopOf = std::mem::transmute(*table.add(4));
            method(manager, hwnd(w), id.as_ptr())
        });
        let GUID {
            data1,
            data2,
            data3,
            data4,
        } = id.get();
        let number = u64::from_be_bytes(data4);
        // Windows that show on every desktop have one of the last two.
        const NONE: [&str; 3] = [
            "00000000000000000000000000000000",
            "bb64d5b74de34ab2a87cdb7601aea7dc",
            "c2ddea6866f24cf982641bfd00fbbbac",
        ];
        let id = format!("{data1:08x}{data2:04x}{data3:04x}{number:016x}");
        (result >= 0 && !NONE.contains(&id.as_str())).then_some(id)
    }
}

/// The tests can't plug in a monitor or make a virtual desktop. In a debug build they can write a
/// file that says what to pretend. A release does not have this.
#[cfg(debug_assertions)]
mod pretend {
    use super::*;

    /// Lines of words, with the monitors and the number of the desktop that is in view.
    fn lines() -> Option<Vec<Vec<String>>> {
        let text = std::fs::read_to_string(std::env::var_os("FRACTALWM_PRETEND")?).ok()?;
        let words = |l: &str| l.split(' ').map(String::from).collect();
        Some(text.lines().map(words).collect())
    }

    pub fn monitors() -> Option<Vec<Monitor>> {
        let monitor = |l: &Vec<String>| {
            let [kind, name, numbers @ ..] = l.as_slice() else {
                return None;
            };
            let n: Vec<f64> = numbers.iter().filter_map(|n| n.parse().ok()).collect();
            let &[x, y, w, h, dpi, ref bar @ ..] = n.as_slice() else {
                return None;
            };
            let (name, all) = (name.clone(), Rect { x, y, w, h });
            // A taskbar at the top.
            let bar = bar.first().unwrap_or(&0.0);
            let area = Rect {
                y: y + bar,
                h: h - bar,
                ..all
            };
            (kind == "monitor").then_some(Monitor {
                name,
                all,
                area,
                dpi,
            })
        };
        let found: Vec<_> = lines()?.iter().filter_map(monitor).collect();
        (!found.is_empty()).then_some(found)
    }

    /// The desktop a window says it is on, if it is not on all of them, and the one in view.
    pub fn desktop(w: WindowId) -> Option<(Option<String>, String)> {
        const ALL: usize = 99;
        let lines = lines()?;
        let now = lines.iter().find(|l| l[0] == "desktop")?.get(1)?.clone();
        let is = unsafe { GetPropW(hwnd(w), wide("fractalWM.Desktop").as_ptr()) } as usize;
        (is != 0).then(|| ((is != ALL).then(|| is.to_string()), now))
    }
}
