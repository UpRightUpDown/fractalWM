#![windows_subsystem = "windows"]

mod ask;
mod dialog;
mod events;
mod keys;
mod manager;
mod reach;
mod rescue;
mod screen;
mod shortcuts;
mod stage;
mod startup;
mod tray;
mod update;
mod win;

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use fractalwm::layout::{Rect, WindowId};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, SetProcessShutdownParameters, SetThreadPriority,
    THREAD_PRIORITY_HIGHEST,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use events::{Command, Event};
use manager::Manager;
use win::wide;

const WHEEL: u32 = WM_APP + 2;

/// The hidden window that receives shortcuts, the tray icon and notices from Windows.
static OWNER: AtomicIsize = AtomicIsize::new(0);
/// Where Alt and the wheel zoom. Elsewhere they are left to the app under the pointer.
static ZOOMABLE: Mutex<Vec<Rect>> = Mutex::new(Vec::new());
/// Explorer sends this message when it has restarted.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn main() {
    // First, because the copy that puts windows back needs real pixels as well.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if win::is_elevated() {
        // The saved places are in a folder that every program of this user can change. With
        // administrator rights, those programs could use us to reach files they must not.
        say(
            "fractalWM does not run as administrator, because other programs could then use it to \
             get those rights.\n\nStart it the normal way. Windows that run as administrator stay \
             floating.",
        );
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, process] = args.as_slice()
        && flag == "--guard"
    {
        rescue::guard(process.parse().unwrap_or(0));
        return;
    }
    unsafe {
        let lock = CreateMutexW(null(), 1, wide("fractalWM.Running").as_ptr());
        if lock.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }
    // Left over when both copies were killed.
    rescue::restore(None);
    if let Err(e) = rescue::start_guard() {
        // Without it, being killed would leave windows scattered.
        say(&format!(
            "fractalWM could not start its safety copy, so it did not start.\n\n{e}"
        ));
        return;
    }
    // Hear about signing out before the other apps close, while the layout is still whole.
    unsafe { SetProcessShutdownParameters(0x3ff, 0) };
    // Without the file, being killed would leave them scattered too.
    let saved = rescue::patiently(100, || rescue::save(&HashMap::new(), win::snapping()));
    if let Err(e) = saved {
        say(&format!(
            "fractalWM can't save its files, so it did not start.\n\n{e}"
        ));
        return;
    }
    dialog::follow_colours();
    let owner = make_owner();
    // Before the manager looks at the windows, so that nothing they do in between is missed.
    watch_windows();
    let mut manager = Manager::new(owner);
    if let Some(text) = keys::register(owner) {
        manager.tray().notice("Some shortcuts will not work", &text);
    } else if manager.is_new() {
        // Nothing else on the screen says so.
        let text = "Drag a window to an edge of the screen to dock it. Right-click the icon by the \
                    clock for the menu.";
        manager.tray().notice("fractalWM is running", text);
    }
    reach::start_soon(owner);
    update::watch(owner);
    std::thread::spawn(watch_wheel);
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    run(&mut manager);
    manager.quit();
}

fn run(manager: &mut Manager) {
    loop {
        unsafe {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if events::has_ended() {
            unsafe { WaitMessage() };
            continue;
        }
        while let Some(event) = events::next() {
            match event {
                Event::Command(Command::Quit) | Event::Picked(Command::Quit) => return,
                Event::Picked(Command::Shortcuts) => shortcuts::show(),
                event => manager.handle(event),
            }
        }
        let wait = manager.tick();
        if let Ok(mut zoomable) = ZOOMABLE.lock() {
            *zoomable = manager.zoomable();
        }
        if !wait.is_zero() && events::is_empty() {
            let wait = u32::try_from(wait.as_millis() + 1).unwrap_or(u32::MAX);
            unsafe { MsgWaitForMultipleObjects(0, null(), 0, wait, QS_ALLINPUT) };
        }
    }
}

/// Show a message without holding up the windows.
fn say(text: &str) {
    let text = wide(text);
    let show = move || unsafe {
        // Windows may refuse to give it the focus or to raise it, and it would open below the
        // backdrop then. A window stays above its owner, so it gets one that is always on top.
        let (name, none) = (wide("STATIC"), null_mut());
        let (name, ex) = (name.as_ptr(), WS_EX_TOPMOST | WS_EX_TOOLWINDOW);
        let above = CreateWindowExW(
            ex,
            name,
            name,
            WS_POPUP,
            0,
            0,
            0,
            0,
            none,
            none,
            none,
            null(),
        );
        let title = wide("fractalWM");
        MessageBoxW(above, text.as_ptr(), title.as_ptr(), MB_SETFOREGROUND);
        DestroyWindow(above);
    };
    if OWNER.load(Ordering::Relaxed) == 0 {
        show();
    } else {
        std::thread::spawn(show);
    }
}

fn make_owner() -> HWND {
    unsafe {
        let instance = GetModuleHandleW(null());
        let name = wide("fractalWM.Owner");
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&class);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Relaxed,
        );
        let none = null_mut();
        let name = name.as_ptr();
        let owner = CreateWindowExW(0, name, name, 0, 0, 0, 0, 0, none, none, instance, null());
        OWNER.store(owner as isize, Ordering::Relaxed);
        owner
    }
}

unsafe extern "system" fn on_message(w: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY => {
            if let Some(command) = keys::command(wp) {
                events::push(Event::Command(command));
            }
        }
        WHEEL => events::push(Event::Wheel(wp != 0)),
        tray::MESSAGE => match lp as u32 {
            WM_LBUTTONUP => events::push(Event::Command(Command::Everything)),
            WM_RBUTTONUP => events::push(Event::Menu),
            NIN_BALLOONUSERCLICK if tray::is_about_update() => {
                events::push(Event::Picked(Command::Update));
            }
            _ => {}
        },
        WM_COMMAND => {
            if let Some(command) = tray::command(wp & 0xffff) {
                events::push(Event::Picked(command));
            }
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if message == WM_SETTINGCHANGE {
                dialog::follow_colours();
                events::push(Event::Setting(wp as u32));
            }
            events::push(Event::ScreenChanged);
        }
        // The user is signing out. Windows closes the apps itself, and can end fractalWM as soon as
        // this returns.
        WM_ENDSESSION if wp != 0 => {
            events::end();
            rescue::store_kept_layouts();
            rescue::restore(None);
        }
        ask::MESSAGE => events::push(Event::Named),
        reach::MESSAGE => events::push(Event::Helper),
        update::MESSAGE => events::push(Event::Update),
        WM_CLOSE => events::push(Event::Command(Command::Quit)),
        m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => events::push(Event::TaskbarCreated),
        _ => return unsafe { DefWindowProcW(w, message, wp, lp) },
    }
    0
}

fn watch_windows() {
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    ];
    for (from, to) in ranges {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        unsafe { SetWinEventHook(from, to, null_mut(), Some(on_window_event), 0, 0, flags) };
    }
}

unsafe extern "system" fn on_window_event(
    _: HWINEVENTHOOK,
    event: u32,
    w: HWND,
    object: i32,
    child: i32,
    _: u32,
    time: u32,
) {
    // Only whole top-level windows. A destroyed one can no longer say what it was.
    let is_whole = object == OBJID_WINDOW && child == 0 && !w.is_null();
    if is_whole && (event == EVENT_OBJECT_DESTROY || unsafe { GetAncestor(w, GA_ROOT) } == w) {
        events::push(Event::Window(event, w as WindowId, time));
    }
}

fn is_zoomable(point: (f64, f64)) -> bool {
    let areas = ZOOMABLE.lock();
    areas.is_ok_and(|all| all.iter().any(|r| r.contains(point)))
}

/// Runs on its own thread, because Windows holds up the mouse until the hook answers.
fn watch_wheel() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), GetModuleHandleW(null()), 0);
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {}
    }
}

unsafe extern "system" fn on_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let held = |key: u16| GetAsyncKeyState(key as i32) < 0;
        if code >= 0
            && wp as u32 == WM_MOUSEWHEEL
            && held(VK_MENU)
            && ![VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(held)
            && is_zoomable(win::cursor())
        {
            // SAFETY: for this hook and message, `lp` points to an MSLLHOOKSTRUCT.
            let turned = ((*(lp as *const MSLLHOOKSTRUCT)).mouseData >> 16) as i16;
            let owner = OWNER.load(Ordering::Relaxed) as *mut c_void;
            PostMessageW(owner, WHEEL, (turned > 0) as usize, 0);
            // An app opens its menu when Alt goes down and up with nothing in between. This key
            // means nothing to any app, and breaks that up.
            let mut input: INPUT = zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki.wVk = 0xE8;
            input.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
            SendInput(1, &input, size_of::<INPUT>() as i32);
            return 1;
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}
