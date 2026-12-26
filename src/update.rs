//! Finds out about new versions, and installs one when the user asks for it.
//!
//! fractalWM goes online for nothing else. It asks GitHub for the newest version, and says nothing
//! but its own name.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Error, Result, Write};
use std::mem::take;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{sleep, spawn};
use std::time::Duration;

use fractalwm::release;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::rescue;
use crate::win::wide;

/// Tells the main window that something changed here.
pub const MESSAGE: u32 = WM_APP + 5;

const NOW: &str = env!("CARGO_PKG_VERSION");
/// Signing in is a busy time.
const FIRST: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// When there was no answer.
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// The installer has about 3 MB.
const LARGEST: usize = 100 << 20;
/// The version that the user has heard about.
const TOLD: &str = "update.txt";
const FOLDER: &str = "update";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Next {
    /// This is the newest one, as far as we know.
    #[default]
    None,
    Found(String),
    /// It is on its way here, or its installer is open.
    Coming(String),
}

struct State {
    next: Next,
    /// The user has not heard about it yet.
    is_news: bool,
    has_failed: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    next: Next::None,
    is_news: false,
    has_failed: false,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn next() -> Next {
    state().next.clone()
}

/// The version to tell the user about, once.
pub fn news() -> Option<String> {
    let mut state = state();
    match &state.next {
        Next::Found(version) if state.is_news => {
            let version = version.clone();
            state.is_news = false;
            // Without the file the user hears it again at the next start.
            let _ = rescue::store(TOLD, &version, false);
            Some(version)
        }
        _ => None,
    }
}

/// Whether the last update failed, once.
pub fn has_failed() -> bool {
    take(&mut state().has_failed)
}

/// Look for a new version now and then.
pub fn watch(owner: HWND) {
    let owner = owner as isize;
    spawn(move || {
        // The installer of this version, which is done.
        let _ = fs::remove_dir_all(rescue::folder().join(FOLDER));
        sleep(FIRST);
        loop {
            let wait = match look() {
                Ok(Some(version)) => {
                    let told = fs::read_to_string(rescue::folder().join(TOLD));
                    let mut state = state();
                    let is_known =
                        matches!(&state.next, Next::Found(v) | Next::Coming(v) if *v == version);
                    if !is_known && !matches!(state.next, Next::Coming(_)) {
                        state.is_news = told.ok().as_deref() != Some(&version);
                        state.next = Next::Found(version);
                        tell(owner);
                    }
                    DAY
                }
                Ok(None) => DAY,
                Err(_) => AGAIN,
            };
            sleep(wait);
        }
    });
}

fn tell(owner: isize) {
    unsafe { PostMessageW(owner as HWND, MESSAGE, 0, 0) };
}

fn look() -> Result<Option<String>> {
    let answer = Answer::to(&release::latest(), false)?;
    let address = answer.header(WINHTTP_QUERY_LOCATION)?;
    Ok(release::newer(&address, NOW))
}

/// Get the installer of the version that was found, and start it. It asks fractalWM to quit, and
/// starts the new one.
pub fn install(owner: HWND) {
    let mut state = state();
    let Next::Found(version) = state.next.clone() else {
        return;
    };
    state.next = Next::Coming(version.clone());
    drop(state);
    let owner = owner as isize;
    spawn(move || {
        // The installer ends fractalWM. It comes to its own end first when something is wrong, or
        // when the user closes it.
        let done = fetch(&version).and_then(|mut setup| match setup.wait()?.success() {
            true => Ok(()),
            false => Err(Error::other("the installer stopped")),
        });
        let mut state = self::state();
        state.has_failed = done.is_err();
        state.next = Next::Found(version);
        drop(state);
        tell(owner);
    });
}

fn fetch(version: &str) -> Result<Child> {
    let answer = Answer::to(&release::download(version), true)?;
    if answer.number(WINHTTP_QUERY_STATUS_CODE)? != 200 {
        return Err(Error::other("GitHub does not have it"));
    }
    let size = answer.number(WINHTTP_QUERY_CONTENT_LENGTH)? as usize;
    if size > LARGEST {
        return Err(Error::other("too large"));
    }
    let program = answer.read(size)?;
    let folder = rescue::folder().join(FOLDER);
    fs::create_dir_all(&folder)?;
    let path = folder.join(release::setup(version));
    let mut file = File::create(&path)?;
    file.write_all(&program)?;
    drop(file);
    // Something that scans files can still have it open.
    rescue::patiently(100, || Command::new(&path).spawn())
}

/// Closes what WinHTTP opened.
struct Handle(*mut c_void);

impl Handle {
    fn new(from: *mut c_void) -> Result<Self> {
        match from.is_null() {
            true => Err(Error::last_os_error()),
            false => Ok(Handle(from)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// What GitHub answers. The handles close in this order.
struct Answer {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Answer {
    /// Ask for something, over a connection that is always encrypted. Windows checks that it is
    /// GitHub, and does not follow an address that is not encrypted.
    fn to(path: &str, follows: bool) -> Result<Self> {
        let (agent, host, path) = (wide("fractalWM"), wide(release::HOST), wide(path));
        let done = |result| match result {
            0 => Err(Error::last_os_error()),
            _ => Ok(()),
        };
        unsafe {
            let kind = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
            let session = Handle::new(WinHttpOpen(agent.as_ptr(), kind, null(), null(), 0))?;
            done(WinHttpSetTimeouts(
                session.0, 10_000, 10_000, 10_000, 30_000,
            ))?;
            let port = INTERNET_DEFAULT_HTTPS_PORT;
            let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                null(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            let off = match follows {
                true => WINHTTP_DISABLE_COOKIES,
                false => WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
            };
            let what = WINHTTP_OPTION_DISABLE_FEATURE;
            done(WinHttpSetOption(
                request.0,
                what,
                (&raw const off).cast(),
                4,
            ))?;
            done(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
            done(WinHttpReceiveResponse(request.0, null_mut()))?;
            Ok(Answer {
                request,
                _connection: connection,
                _session: session,
            })
        }
    }

    fn number(&self, what: u32) -> Result<u32> {
        let (mut number, mut size) = (0u32, 4);
        let what = what | WINHTTP_QUERY_FLAG_NUMBER;
        let into = (&raw mut number).cast();
        let done = unsafe {
            WinHttpQueryHeaders(self.request.0, what, null(), into, &mut size, null_mut())
        };
        match done {
            0 => Err(Error::last_os_error()),
            _ => Ok(number),
        }
    }

    fn header(&self, what: u32) -> Result<String> {
        let mut text = [0u16; 1024];
        let mut size = size_of_val(&text) as u32;
        let into = text.as_mut_ptr().cast();
        let done = unsafe {
            WinHttpQueryHeaders(self.request.0, what, null(), into, &mut size, null_mut())
        };
        match done {
            0 => Err(Error::last_os_error()),
            _ => Ok(String::from_utf16_lossy(&text[..size as usize / 2])),
        }
    }

    /// All of it, which has to be as much as GitHub said.
    fn read(&self, size: usize) -> Result<Vec<u8>> {
        let mut out = vec![0; size];
        let mut done = 0;
        while done < size {
            let (mut n, left) = (0, (size - done) as u32);
            let into = out[done..].as_mut_ptr().cast();
            if unsafe { WinHttpReadData(self.request.0, into, left, &mut n) } == 0 {
                return Err(Error::last_os_error());
            }
            if n == 0 {
                return Err(Error::other("it stopped halfway"));
            }
            done += n as usize;
        }
        Ok(out)
    }
}
