//! Moves the windows of programs that run as administrator, because fractalWM itself has no right
//! to. Every program of the user can ask it, so it does only what `acts` lists, and only to whole
//! windows of apps. It reads nothing that the user's programs can change, and starts nothing.
//!
//! `--install <user>` puts it in place, `--remove` takes it away again, and `--is-installed` tells
//! whether it is there for this user.
#![windows_subsystem = "windows"]

use std::fs::{self, File};
use std::io::{Error, Read, Result, Write};
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::process::exit;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{sleep, spawn};
use std::time::Duration;

use fractalwm::acts::{Act, SIZE, answers};
use fractalwm::helper::{self, DONE, EXE, LET_GO, OTHER_USER, TASK, VERSION};
use fractalwm::layout::WindowId;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// fractalWM and its safety copy, and those of a next start that comes while the last ones end.
const CLIENTS: u32 = 4;
/// How long it stays when nobody needs it.
const IDLE: Duration = Duration::from_secs(10);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] => serve(),
        ["--install", user] => install(user),
        ["--remove"] => remove(),
        // This needs no permission. The uninstaller asks it, so that it does not ask the user for
        // nothing.
        ["--is-installed"] => helper::is_installed().map(|yes| if yes { DONE } else { 1 }),
        _ => Err(Error::other("unknown")),
    };
    exit(match result {
        Ok(code) => code as i32,
        Err(e) => e.raw_os_error().filter(|&code| code != 0).unwrap_or(1),
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// Doing what fractalWM asks

fn serve() -> Result<u32> {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Its own user may read, write and look at it, but not offer a pipe with the same name. That is
    // for administrators. Programs with less rights than normal ones, such as the parts of a browser
    // that show pages, can't open it at all.
    let rights = format!(
        "D:P(A;;GA;;;BA)(A;;0x100183;;;{})S:(ML;;NWNRNX;;;ME)",
        helper::user()?
    );
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(&rights).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name = wide(&helper::pipe());
    let mut first = FILE_FLAG_FIRST_PIPE_INSTANCE;
    spawn(end_when_idle);
    loop {
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | first,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                CLIENTS,
                SIZE as u32,
                SIZE as u32,
                0,
                &security,
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            let e = Error::last_os_error();
            // Another helper runs already, or someone took the name.
            if first != 0 {
                return Err(e);
            }
            // As many as there can be.
            sleep(Duration::from_millis(200));
            continue;
        }
        first = 0;
        // SAFETY: the handle is new and nothing else has it.
        let pipe = unsafe { (File::from_raw_handle(pipe), pipe) };
        let is_there = unsafe {
            ConnectNamedPipe(pipe.1, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if is_there {
            BUSY.fetch_add(1, Ordering::Relaxed);
            spawn(move || {
                let _ = answer(pipe.0);
                BUSY.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }
}

static BUSY: AtomicUsize = AtomicUsize::new(0);

fn end_when_idle() {
    let mut idle = Duration::ZERO;
    while idle < IDLE {
        sleep(Duration::from_secs(1));
        idle = match BUSY.load(Ordering::Relaxed) {
            0 => idle + Duration::from_secs(1),
            _ => Duration::ZERO,
        };
    }
    exit(0);
}

/// Until fractalWM ends, or says something that makes no sense.
fn answer(mut pipe: File) -> Result<()> {
    pipe.write_all(&[VERSION])?;
    let mut message = [0; SIZE];
    loop {
        pipe.read_exact(&mut message)?;
        let Some(act) = Act::read(&message) else {
            return Ok(());
        };
        let done = allowed(act).is_some_and(|act| act.run());
        pipe.write_all(&[done as u8])?;
    }
}

/// What may be done, or nothing.
fn allowed(act: Act) -> Option<Act> {
    let act = match act {
        Act::Below { w, above, later } => {
            // Only one of them counts, and the other can be on top of everything for a moment.
            let to = if answers(w) { above } else { later };
            let (above, later) = (to, to);
            // What is put next to a window that stays on top stays on top too.
            (is_whole(to) && !is_topmost(to)).then_some(Act::Below { w, above, later })?
        }
        act => act,
    };
    let w = act.window();
    // An app that hides a window has its reasons.
    let is_visible = unsafe { IsWindowVisible(w as _) != 0 };
    let is_fine = match act {
        // The dialogs of an app go down with its window.
        Act::Below { .. } => is_visible && is_whole(w) && !is_topmost(w),
        Act::Show { .. } => is_visible && is_app(w),
        Act::Place { .. } | Act::PutBack { .. } => is_app(w),
    };
    is_fine.then_some(act)
}

/// A whole window of an app, as fractalWM arranges them. The dialogs of an app have an owner.
fn is_app(w: WindowId) -> bool {
    let h = w as _;
    unsafe {
        is_whole(w)
            && GetWindow(h, GW_OWNER).is_null()
            && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
    }
}

/// Not a part of a window.
fn is_whole(w: WindowId) -> bool {
    let h = w as _;
    unsafe { IsWindow(h) != 0 && GetAncestor(h, GA_ROOT) == h }
}

fn is_topmost(w: WindowId) -> bool {
    unsafe { GetWindowLongPtrW(w as _, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

// Coming and going

/// Copy itself to the folder for programs, and tell Windows to start it there when fractalWM asks.
fn install(user: &str) -> Result<u32> {
    // Someone who is not an administrator can give the password of one here. The helper would then
    // run as that one, or without the rights it needs.
    if helper::user()? != user {
        return Ok(OTHER_USER);
    }
    // Read it before anything that takes a while. Another program of the user can put a different
    // file in its place, and the user said yes to this one.
    let program = fs::read(std::env::current_exe()?)?;
    let folder = helper::folder()?;
    fs::create_dir_all(&folder)?;
    let (exe, task) = (folder.join(EXE), helper::task(user));
    // Another user of this PC can have the same one, and it can be running.
    if fs::read(&exe).ok().as_ref() != Some(&program) {
        stop(&task)?;
        patiently(|| fs::write(&exe, &program))?;
    }
    // This has to be a file, and here no other program can change it before it is read.
    let file = folder.join("task.xml");
    let text: Vec<u8> = ['\u{feff}']
        .into_iter()
        .chain(describe(user, &exe).chars())
        .collect::<String>()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(&file, text)?;
    let path = file.display().to_string();
    let done = helper::schtasks(&["/create", "/f", "/tn", &task, "/xml", &path]);
    let _ = fs::remove_file(&file);
    match done? {
        true => Ok(DONE),
        false => Err(Error::other("Windows refused the task")),
    }
}

fn remove() -> Result<u32> {
    if !has_let_go() {
        return Err(Error::other("fractalWM still needs it"));
    }
    let user = helper::user()?;
    let task = helper::task(&user);
    stop(&task)?;
    // It may be gone already, and only then may this fail.
    let _ = helper::schtasks(&["/delete", "/f", "/tn", &task]);
    // Another user of this PC can have a task that needs the file.
    let mut is_needed = false;
    for file in fs::read_dir(tasks_folder()?)? {
        let name = file?.file_name();
        let of = name.to_string_lossy().strip_prefix(TASK).map(String::from);
        if of.as_ref() == Some(&user) {
            return Err(Error::other("Windows kept the task"));
        }
        is_needed |= of.is_some();
    }
    if !is_needed {
        let folder = helper::folder()?;
        let gone = || match fs::remove_file(folder.join(EXE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        patiently(gone)?;
        // Only when it is empty.
        let _ = fs::remove_dir(folder);
    }
    Ok(DONE)
}

/// The user said yes just now, and fractalWM needs the helper once more, to put windows back. The
/// uninstaller comes here after fractalWM has ended, and then there is nothing to wait for.
fn has_let_go() -> bool {
    unsafe {
        let event = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(LET_GO).as_ptr());
        if event.is_null() {
            return true;
        }
        let result = WaitForSingleObject(event, 15_000);
        CloseHandle(event);
        result == WAIT_OBJECT_0
    }
}

/// Where Windows keeps its tasks.
fn tasks_folder() -> Result<std::path::PathBuf> {
    let mut folder = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), folder.len() as u32) } as usize;
    let folder = String::from_utf16_lossy(folder.get(..n).unwrap_or_default());
    match folder.is_empty() {
        true => Err(Error::last_os_error()),
        false => Ok(Path::new(&folder).join("Tasks")),
    }
}

/// The one that runs keeps its file from being changed.
fn stop(task: &str) -> Result<()> {
    helper::schtasks(&["/end", "/tn", task]).map(drop)
}

/// Its end takes a moment, and an antivirus scan can hold the file for a while.
fn patiently<T>(act: impl Fn() -> Result<T>) -> Result<T> {
    for _ in 0..50 {
        if let Ok(done) = act() {
            return Ok(done);
        }
        sleep(Duration::from_millis(100));
    }
    act()
}

/// Started only on request, by the user it is for, as an administrator. Windows' own defaults would
/// end it on battery power and after three days, and give it little time to run.
fn describe(user: &str, exe: &Path) -> String {
    let exe = exe.display().to_string();
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>fractalWM</Author>
    <Description>Lets fractalWM move the windows of programs that run as administrator.</Description>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
    </Exec>
  </Actions>
</Task>"#
    )
}
