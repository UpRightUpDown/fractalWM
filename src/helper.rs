//! Where the helper for administrator windows is, and how the program finds it.
//!
//! Windows does not let a normal program move the windows of one that runs as administrator. The
//! helper runs as administrator and does it, on request. It is in a folder that only administrators
//! can change, and a task of Windows starts it, so that the user is asked once and not every time.

use std::io::{Error, Result};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, GetCurrentProcess, GetCurrentProcessId, OpenProcessToken,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};

/// The helper says this first. With another number it is from another version, and has to be put in
/// place again. Raise it with every change to the helper or to `acts`.
pub const VERSION: u8 = 1;
/// How the helper's own file ends when it was started to put itself in place, or to go.
pub const DONE: u32 = 0;
/// Another user's password was given, and that user is not the one who runs fractalWM. Windows keeps
/// this bit free for programs, so none of its own errors looks like this.
pub const OTHER_USER: u32 = 1 << 29;

pub const EXE: &str = "fractalwm-helper.exe";
/// An event that fractalWM sets when it no longer needs the helper that is about to go.
pub const LET_GO: &str = "fractalWM.LetGo";
/// The start of the name of its task. Each user has one.
pub const TASK: &str = "fractalWM.Helper.";

/// Every user who is signed in has their own.
pub fn pipe() -> String {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    format!(r"\\.\pipe\fractalWM.Helper.{session}")
}

pub fn task(user: &str) -> String {
    format!(r"\{TASK}{user}")
}

/// Where the helper lives. A program of the user can change what its environment says about this
/// folder, so this asks Windows.
pub fn folder() -> Result<PathBuf> {
    let mut path = null_mut();
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut path) };
    let found = (result >= 0).then(|| unsafe { text(path) });
    unsafe { CoTaskMemFree(path.cast()) };
    let found = found.ok_or_else(|| Error::other("Windows does not say where programs go"))?;
    Ok(PathBuf::from(found).join("fractalWM"))
}

/// Whether this user turned it on. This says nothing about its version. The file is there too when
/// only another user of this PC did.
pub fn is_installed() -> Result<bool> {
    Ok(folder()?.join(EXE).exists() && schtasks(&["/query", "/tn", &task(&user()?)])?)
}

/// The user this program runs as, the way Windows writes it.
pub fn user() -> Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(Error::last_os_error());
        }
        // Room for the longest one, on the right boundary for what is in there.
        let (mut found, mut size) = ([0u64; 32], 0);
        let room = size_of_val(&found) as u32;
        let into = found.as_mut_ptr().cast();
        let done = GetTokenInformation(token, TokenUser, into, room, &mut size);
        CloseHandle(token);
        let mut out = null_mut();
        // SAFETY: Windows filled `found` with a TOKEN_USER, and what that points to is in there.
        if done == 0
            || ConvertSidToStringSidW((*found.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut out)
                == 0
        {
            return Err(Error::last_os_error());
        }
        let user = text(out).to_string_lossy().into_owned();
        LocalFree(out.cast());
        Ok(user)
    }
}

/// Run Windows' own program for tasks. Returns whether it did what it was asked.
pub fn schtasks(with: &[&str]) -> Result<bool> {
    let mut folder = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), folder.len() as u32) } as usize;
    let folder = folder.get(..n).filter(|f| !f.is_empty());
    let folder = folder.ok_or_else(|| Error::other("Windows does not say where it is"))?;
    let program = PathBuf::from(std::ffi::OsString::from_wide(folder)).join("schtasks.exe");
    let mut command = Command::new(program);
    let done = command
        .args(with)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    Ok(done.status.success())
}

/// # Safety
/// `from` points to text that ends with a zero.
unsafe fn text(from: *const u16) -> std::ffi::OsString {
    let mut n = 0;
    unsafe {
        while *from.add(n) != 0 {
            n += 1;
        }
        std::ffi::OsString::from_wide(std::slice::from_raw_parts(from, n))
    }
}
