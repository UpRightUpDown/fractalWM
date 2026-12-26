//! The keyboard shortcuts.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};

use fractalwm::layout::Side;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

use crate::events::Command;

const CTRL_ALT: u32 = MOD_CONTROL | MOD_ALT;
/// Their place in the list is the number Windows knows them by.
const KEYS: [(u32, u16, Command, &str); 12] = [
    (
        CTRL_ALT,
        VK_SPACE,
        Command::Everything,
        "Ctrl+Alt+Space: Show everything, or go back",
    ),
    (
        CTRL_ALT,
        VK_UP,
        Command::Out,
        "Ctrl+Alt+Up: Step out a level",
    ),
    (
        CTRL_ALT,
        VK_DOWN,
        Command::In,
        "Ctrl+Alt+Down: Step in a level",
    ),
    (
        CTRL_ALT,
        VK_LEFT,
        Command::Sideways(Side::Left),
        "Ctrl+Alt+Left: Go to the left",
    ),
    (
        CTRL_ALT,
        VK_RIGHT,
        Command::Sideways(Side::Right),
        "Ctrl+Alt+Right: Go to the right",
    ),
    (
        CTRL_ALT | MOD_SHIFT,
        VK_UP,
        Command::Sideways(Side::Top),
        "Ctrl+Alt+Shift+Up: Go up",
    ),
    (
        CTRL_ALT | MOD_SHIFT,
        VK_DOWN,
        Command::Sideways(Side::Bottom),
        "Ctrl+Alt+Shift+Down: Go down",
    ),
    (CTRL_ALT, VK_OEM_4, Command::Back, "Ctrl+Alt+[: Back"),
    (CTRL_ALT, VK_OEM_6, Command::Forward, "Ctrl+Alt+]: Forward"),
    (
        CTRL_ALT,
        VK_RETURN,
        Command::Focused,
        "Ctrl+Alt+Enter: This window on its own, or go back",
    ),
    (
        CTRL_ALT,
        VK_NEXT,
        Command::Tab(true),
        "Ctrl+Alt+Page Down: Next tab",
    ),
    (
        CTRL_ALT,
        VK_PRIOR,
        Command::Tab(false),
        "Ctrl+Alt+Page Up: Previous tab",
    ),
];

/// Ctrl+Alt+1 to 9 go to the saved views. Their numbers for Windows start here.
const VIEWS: usize = 100;
const DIGITS: usize = 9;

/// The shortcuts that work, one bit for each. The ones for views come and go.
static WORKING: AtomicU32 = AtomicU32::new(0);
/// Includes the ones that no view needs yet.
static VIEW_KEYS: AtomicU32 = AtomicU32::new(0);

fn has(working: &AtomicU32, i: usize) -> bool {
    working.load(Ordering::Relaxed) & (1 << i) != 0
}

/// The shortcuts that work, and what each one does.
pub fn list() -> Vec<(String, String)> {
    let mut all: Vec<_> = working().map(|(_, text)| text.to_string()).collect();
    let digits = (0..DIGITS).filter(|&i| has(&VIEW_KEYS, i));
    let digits: Vec<_> = digits.map(|i| (i + 1).to_string()).collect();
    let digits = match digits.len() {
        DIGITS => "1 to 9".to_string(),
        _ => digits.join(", "),
    };
    if !digits.is_empty() {
        all.push(format!("Ctrl+Alt+{digits}: Go to a saved view"));
    }
    let split = |text: String| {
        let (keys, what) = text.split_once(": ")?;
        Some((keys.to_string(), what.to_string()))
    };
    all.into_iter().filter_map(split).collect()
}

fn working() -> impl Iterator<Item = (Command, &'static str)> {
    let all = KEYS.iter().enumerate().filter(|(i, _)| has(&WORKING, *i));
    all.map(|(_, (_, _, command, text))| (*command, *text))
}

/// The shortcut to show beside a command in the menu, if it works.
pub fn key_of(command: Command) -> Option<&'static str> {
    let (_, text) = working().find(|(c, _)| *c == command)?;
    text.split(": ").next()
}

/// What a shortcut does.
pub fn command(id: usize) -> Option<Command> {
    match id.checked_sub(VIEWS) {
        Some(view) => Some(Command::View(view)),
        None => KEYS.get(id).map(|(_, _, command, _)| *command),
    }
}

/// Returns what to tell the user when some of them don't work.
pub fn register(owner: HWND) -> Option<String> {
    let (mut taken, mut typing) = (Vec::new(), Vec::new());
    for (id, (modifiers, key, _, text)) in KEYS.iter().enumerate() {
        let name = text.split(": ").next().unwrap_or(text);
        if types_something(*key) {
            typing.push(name);
        } else if !add(owner, id, *modifiers, *key) {
            taken.push(name);
        } else {
            WORKING.fetch_or(1 << id, Ordering::Relaxed);
        }
    }
    register_views(owner, 0);
    let digits = (0..DIGITS).filter(|&i| types_something(digit(i)));
    let digits: Vec<_> = digits.map(|i| format!("Ctrl+Alt+{}", i + 1)).collect();
    typing.extend(digits.iter().map(String::as_str));
    let mut out = Vec::new();
    if !taken.is_empty() {
        out.push(format!("Another app already uses {}.", taken.join(", ")));
    }
    if !typing.is_empty() {
        let names = typing.join(", ");
        out.push(format!("Your keyboard types a character with {names}."));
    }
    (!out.is_empty()).then(|| out.join(" "))
}

/// Take the shortcuts for the first `count` views, and leave the others to other apps.
pub fn register_views(owner: HWND, count: usize) {
    let mut working = 0;
    for i in 0..DIGITS {
        unsafe { UnregisterHotKey(owner, (VIEWS + i) as i32) };
        let is_ours = || i >= count || add(owner, VIEWS + i, CTRL_ALT, digit(i));
        if !types_something(digit(i)) && is_ours() {
            working |= 1 << i;
        }
    }
    VIEW_KEYS.store(working, Ordering::Relaxed);
}

/// The shortcut to show beside a view in the menu.
pub fn view_key(view: usize) -> Option<String> {
    let is_working = view < DIGITS && has(&VIEW_KEYS, view);
    is_working.then(|| format!("Ctrl+Alt+{}", view + 1))
}

fn digit(view: usize) -> u16 {
    VK_1 + view as u16
}

fn add(owner: HWND, id: usize, modifiers: u32, key: u16) -> bool {
    unsafe { RegisterHotKey(owner, id as i32, modifiers | MOD_NOREPEAT, key as u32) != 0 }
}

/// Ctrl and Alt together are the same as Alt Gr, which types characters such as { on many
/// keyboards. Those must keep working, whichever of the user's keyboards is in use.
fn types_something(key: u16) -> bool {
    let mut keyboards = [null_mut(); 32];
    let count = unsafe { GetKeyboardLayoutList(32, keyboards.as_mut_ptr()) };
    let mut keyboards = keyboards.iter().take(count.max(0) as usize);
    keyboards.any(|&keyboard| types_something_on(key, keyboard))
}

fn types_something_on(key: u16, layout: HKL) -> bool {
    /// Leaves an accent that was typed before alone.
    const NO_CHANGE: u32 = 4;
    let mut held = [0u8; 256];
    for key in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
        held[key as usize] = 0x80;
    }
    let mut typed = [0u16; 8];
    let is_text = |c: &u16| *c >= 0x20 && *c != 0x7f;
    unsafe {
        let scan = MapVirtualKeyExW(key as u32, MAPVK_VK_TO_VSC, layout);
        let (state, out) = (held.as_ptr(), typed.as_mut_ptr());
        let count = ToUnicodeEx(key as u32, scan, state, out, 8, NO_CHANGE, layout);
        // Less than zero is an accent that waits for its letter.
        count < 0 || typed[..count as usize].iter().any(is_text)
    }
}
