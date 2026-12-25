#![windows_subsystem = "windows"]

mod events;
mod manager;
mod rescue;
mod stage;
mod tray;
mod win;

use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use fractalwm::layout::{Side, WindowId};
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
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use events::{Command, Event};
use manager::Manager;
use win::wide;

const WHEEL: u32 = WM_APP + 2;

/// The hidden window that receives shortcuts, the tray icon and notices from Windows.
static OWNER: AtomicIsize = AtomicIsize::new(0);
/// Whether Alt and the wheel should zoom, or be left to the app under the pointer.
static ZOOMABLE: AtomicBool = AtomicBool::new(false);
/// Explorer sends this message when it has restarted.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

const CTRL_ALT: u32 = MOD_CONTROL | MOD_ALT;
const KEYS: [(u32, u16, Command, &str); 12] = [
    (
        CTRL_ALT,
        VK_SPACE,
        Command::Everything,
        "Ctrl+Alt+Space: show everything, or go back",
    ),
    (
        CTRL_ALT,
        VK_UP,
        Command::Out,
        "Ctrl+Alt+Up: step out a level",
    ),
    (
        CTRL_ALT,
        VK_DOWN,
        Command::In,
        "Ctrl+Alt+Down: step in a level",
    ),
    (
        CTRL_ALT,
        VK_LEFT,
        Command::Sideways(Side::Left),
        "Ctrl+Alt+Left: go to the left",
    ),
    (
        CTRL_ALT,
        VK_RIGHT,
        Command::Sideways(Side::Right),
        "Ctrl+Alt+Right: go to the right",
    ),
    (
        CTRL_ALT | MOD_SHIFT,
        VK_UP,
        Command::Sideways(Side::Top),
        "Ctrl+Alt+Shift+Up: go up",
    ),
    (
        CTRL_ALT | MOD_SHIFT,
        VK_DOWN,
        Command::Sideways(Side::Bottom),
        "Ctrl+Alt+Shift+Down: go down",
    ),
    (CTRL_ALT, VK_OEM_4, Command::Back, "Ctrl+Alt+[: back"),
    (CTRL_ALT, VK_OEM_6, Command::Forward, "Ctrl+Alt+]: forward"),
    (
        CTRL_ALT,
        VK_RETURN,
        Command::Focused,
        "Ctrl+Alt+Enter: this window on its own, or go back",
    ),
    (
        CTRL_ALT,
        VK_NEXT,
        Command::Tab(true),
        "Ctrl+Alt+Page Down: next tab",
    ),
    (
        CTRL_ALT,
        VK_PRIOR,
        Command::Tab(false),
        "Ctrl+Alt+Page Up: previous tab",
    ),
];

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
    let owner = make_owner();
    // Before the manager looks at the windows, so that nothing they do in between is missed.
    watch_windows();
    let mut manager = Manager::new(owner);
    register_keys(owner, &manager);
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
                Event::Command(Command::Quit) => return,
                Event::Command(Command::Shortcuts) => {
                    let keys = KEYS.map(|(.., text)| text).join("\n");
                    let mouse = "Alt+scroll: zoom in and out\n\
                                 Drag a window to an edge: dock it\n\
                                 Drag a window to the middle of another: share its place, as tabs\n\
                                 Maximise a docked window: show it on its own, or go back\n\
                                 Double-click the desktop: show it on its own";
                    say(&format!("{keys}\n\n{mouse}"));
                }
                event => manager.handle(event),
            }
        }
        let wait = manager.tick();
        ZOOMABLE.store(manager.is_active(), Ordering::Relaxed);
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
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            wide("fractalWM").as_ptr(),
            MB_SETFOREGROUND,
        );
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
            if let Some((.., command, _)) = KEYS.get(wp) {
                events::push(Event::Command(*command));
            }
        }
        WHEEL => events::push(Event::Wheel(wp != 0)),
        tray::MESSAGE => match lp as u32 {
            WM_LBUTTONUP => events::push(Event::Command(Command::Everything)),
            WM_RBUTTONUP => tray::menu(w),
            _ => {}
        },
        WM_COMMAND => {
            if let Some(command) = tray::command(wp & 0xffff) {
                events::push(Event::Command(command));
            }
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => events::push(Event::ScreenChanged),
        // The user is signing out. Windows closes the apps itself.
        WM_ENDSESSION if wp != 0 => {
            events::end();
            rescue::restore(None);
        }
        WM_CLOSE => events::push(Event::Command(Command::Quit)),
        m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => events::push(Event::TaskbarCreated),
        _ => return unsafe { DefWindowProcW(w, message, wp, lp) },
    }
    0
}

fn register_keys(owner: HWND, manager: &Manager) {
    let mut taken = Vec::new();
    for (id, (modifiers, key, _, text)) in KEYS.iter().enumerate() {
        let modifiers = modifiers | MOD_NOREPEAT;
        if unsafe { RegisterHotKey(owner, id as i32, modifiers, *key as u32) } == 0 {
            taken.push(text.split(": ").next().unwrap_or(text));
        }
    }
    if !taken.is_empty() {
        let text = format!("Another app already uses {}.", taken.join(", "));
        manager.tray().notice("Some shortcuts will not work", &text);
    }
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
    _: u32,
) {
    // Only whole top-level windows. A destroyed one can no longer say what it was.
    let is_whole = object == OBJID_WINDOW && child == 0 && !w.is_null();
    if is_whole && (event == EVENT_OBJECT_DESTROY || unsafe { GetAncestor(w, GA_ROOT) } == w) {
        events::push(Event::Window(event, w as WindowId));
    }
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
            && ZOOMABLE.load(Ordering::Relaxed)
            && held(VK_MENU)
            && !held(VK_CONTROL)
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
