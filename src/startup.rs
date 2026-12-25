//! "Start when I sign in": one value in the list of programs that Windows starts for this user.

use std::env::current_exe;
use std::io::{Error, Result};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_sys::Win32::System::Registry::*;

use crate::win::wide;

/// The uninstaller removes the value with this name.
const NAME: &str = "fractalWM";
const LIST: &str = "Run";
/// Where Task Manager and Settings keep what the user switched off there.
const SWITCHED_OFF: &str = "Explorer\\StartupApproved\\Run";
/// Windows does not start anything with a longer line.
const LONGEST: usize = 260;

/// It starts at sign-in, and it is this copy of the program that does.
pub fn is_on() -> bool {
    let is_this = |line: String| read_text().is_some_and(|l| l.eq_ignore_ascii_case(&line));
    line().is_ok_and(is_this) && !is_switched_off()
}

pub fn turn(on: bool) -> Result<()> {
    if !on {
        return remove(LIST);
    }
    let line = wide(&line()?);
    remove(SWITCHED_OFF)?;
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key(LIST).as_ptr(),
            wide(NAME).as_ptr(),
            REG_SZ,
            line.as_ptr().cast(),
            size_of_val(line.as_slice()) as u32,
        )
    })
}

/// What Windows has to run. Without the quotes, a space in the path would end it.
fn line() -> Result<String> {
    let line = format!("\"{}\"", current_exe()?.display());
    if line.encode_utf16().count() > LONGEST {
        let text = "The path of fractalwm.exe is too long. Move it to a folder with a shorter one.";
        return Err(Error::other(text));
    }
    Ok(line)
}

fn key(name: &str) -> Vec<u16> {
    // The tests stay out of the user's own list.
    #[cfg(debug_assertions)]
    if let Ok(instead) = std::env::var("FRACTALWM_REGISTRY") {
        return wide(&format!("{instead}\\{name}"));
    }
    wide(&format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\{name}"
    ))
}

fn read_text() -> Option<String> {
    let mut text = [0u16; LONGEST + 1];
    let size = read(LIST, RRF_RT_REG_SZ, &mut text)?;
    let text = &text[..size / 2];
    Some(String::from_utf16_lossy(text.strip_suffix(&[0])?))
}

/// The first byte of the mark is odd when it is switched off.
fn is_switched_off() -> bool {
    let mut mark = [0u8; 64];
    read(SWITCHED_OFF, RRF_RT_REG_BINARY, &mut mark).is_some() && mark[0] & 1 == 1
}

/// Fills `into`, and says how many bytes there were. Nothing if it doesn't fit.
fn read<T>(name: &str, kind: REG_ROUTINE_FLAGS, into: &mut [T]) -> Option<usize> {
    let mut size = size_of_val(into) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key(name).as_ptr(),
            wide(NAME).as_ptr(),
            kind,
            null_mut(),
            into.as_mut_ptr().cast(),
            &mut size,
        )
    };
    check(result).ok().map(|()| size as usize)
}

fn remove(name: &str) -> Result<()> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key(name).as_ptr(), wide(NAME).as_ptr()) }
    {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        result => check(result),
    }
}

fn check(result: u32) -> Result<()> {
    match result {
        0 => Ok(()),
        code => Err(Error::from_raw_os_error(code as i32)),
    }
}
