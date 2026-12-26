//! Asks the helper for administrator windows to do what Windows refuses to fractalWM.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{sleep, spawn};
use std::time::Duration;

use fractalwm::acts::Act;
use fractalwm::helper::{self, DONE, EXE, OTHER_USER, VERSION};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HWND};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_HIDE, WM_APP};

use crate::win::wide;

/// Tells the main window that the helper came or went, or that it did not.
pub const MESSAGE: u32 = WM_APP + 4;

static PIPE: Mutex<Option<File>> = Mutex::new(None);
/// The same, for those who only want to know.
static IS_THERE: AtomicBool = AtomicBool::new(false);
static IS_BUSY: AtomicBool = AtomicBool::new(false);
static TROUBLE: Mutex<Option<Trouble>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// It is from another version of fractalWM.
    Old,
    OtherUser,
    Failed,
}

/// Whether windows that run as administrator can be arranged.
pub fn is_there() -> bool {
    IS_THERE.load(Ordering::Relaxed)
}

/// Do something to a window, through the helper if that is needed.
pub fn act(act: Act) {
    if !act.run() && is_there() {
        let mut pipe = PIPE.lock().unwrap_or_else(PoisonError::into_inner);
        let done = pipe.as_mut().map(|pipe| ask(pipe, act));
        if matches!(done, Some(Err(_))) {
            *pipe = None;
            IS_THERE.store(false, Ordering::Relaxed);
            // It should not have ended, because the windows in the layout need it.
            spawn(start);
        }
    }
}

fn ask(pipe: &mut File, act: Act) -> Result<()> {
    pipe.write_all(&act.write())?;
    pipe.read_exact(&mut [0])
}

/// Start the helper if the user turned it on, and wait until it is there.
pub fn start() -> Result<()> {
    if is_there() || !helper::is_installed()? {
        return Ok(());
    }
    let mut last = Error::from(ErrorKind::NotFound);
    for i in 0..100 {
        // One that is about to end can still be there the first time.
        if i % 40 == 0 && !helper::schtasks(&["/run", "/tn", &helper::task(&helper::user()?)])? {
            return Err(Error::other("Windows did not start the helper"));
        }
        match connect() {
            Ok(pipe) => {
                *PIPE.lock().unwrap_or_else(PoisonError::into_inner) = Some(pipe);
                IS_THERE.store(true, Ordering::Relaxed);
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::InvalidData => return Err(e),
            Err(e) => last = e,
        }
        sleep(Duration::from_millis(50));
    }
    Err(last)
}

fn connect() -> Result<File> {
    // Read, write, look at it and wait for it. More than that is for administrators.
    let mut pipe = OpenOptions::new()
        .access_mode(0x100183)
        // Another program may have taken the name. It can find out who we are, but not act as us.
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(helper::pipe())?;
    let mut version = [0];
    pipe.read_exact(&mut version)?;
    match version {
        [VERSION] => Ok(pipe),
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

/// The same, without waiting.
pub fn start_soon(owner: HWND) {
    in_the_background(owner, || match start() {
        Ok(()) => None,
        Err(e) if e.kind() == ErrorKind::InvalidData => Some(Trouble::Old),
        Err(_) => Some(Trouble::Failed),
    });
}

/// Put the helper in place, or take it away. Windows asks the user for permission.
pub fn turn(owner: HWND, on: bool) {
    let above = owner as isize;
    in_the_background(owner, move || {
        // Its file can't change while it runs.
        *PIPE.lock().unwrap_or_else(PoisonError::into_inner) = None;
        IS_THERE.store(false, Ordering::Relaxed);
        let with = match on {
            true => helper::user().map(|user| format!("--install {user}")),
            false => Ok("--remove".into()),
        };
        let done = with.and_then(|with| run_as_administrator(above as HWND, &with));
        match done {
            Ok(DONE) if !on => None,
            Ok(DONE) => start().err().map(|_| Trouble::Failed),
            Ok(OTHER_USER) => Some(Trouble::OtherUser),
            // The user said no, so everything stays as it was.
            Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED as i32) => {
                let _ = start();
                None
            }
            _ => {
                let _ = start();
                Some(Trouble::Failed)
            }
        }
    });
}

/// Run the copy of the helper that came with this program, and return how it ended.
fn run_as_administrator(above: HWND, with: &str) -> Result<u32> {
    let file = std::env::current_exe()?.with_file_name(EXE);
    if !file.exists() {
        return Err(ErrorKind::NotFound.into());
    }
    let (verb, file, with) = (wide("runas"), wide(&file.to_string_lossy()), wide(with));
    unsafe {
        // The shell asks for this. It is fine if it was there already.
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut info: SHELLEXECUTEINFOW = zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.hwnd = above;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = with.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(Error::last_os_error());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// One thing at a time, and tell the main window when it is over.
fn in_the_background(owner: HWND, what: impl FnOnce() -> Option<Trouble> + Send + 'static) {
    if IS_BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let owner = owner as isize;
    spawn(move || {
        let trouble = what();
        *TROUBLE.lock().unwrap_or_else(PoisonError::into_inner) = trouble;
        IS_BUSY.store(false, Ordering::Relaxed);
        unsafe { PostMessageW(owner as HWND, MESSAGE, 0, 0) };
    });
}

/// What went wrong the last time, once.
pub fn trouble() -> Option<Trouble> {
    TROUBLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}
