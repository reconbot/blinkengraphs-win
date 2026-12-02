//! Finding, starting and talking to the tray (ADR 0024).

use crate::{Cmd, render};
use ipc::{Hello, Meeting, Request, Response, Role, pipe};
use std::{
    fs::File,
    io::{BufReader, IsTerminal, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::{
        Console::{
            ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE,
            SetConsoleMode,
        },
        Threading::{
            CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, OpenProcess, PROCESS_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_ENDSESSION},
};

/// How long the tray gets to answer one request.
const ANSWER: Duration = Duration::from_secs(15);

/// Runs `f`, exiting with an error naming `what` if the tray hasn't answered within
/// [`ANSWER`]: a stuck tray must not hang the shell or a script.
fn bounded<T>(what: &str, f: impl FnOnce() -> T) -> T {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let done = Arc::new(AtomicBool::new(false));
    let (flag, what) = (done.clone(), what.to_string());
    thread::spawn(move || {
        thread::sleep(ANSWER);
        if !flag.load(Ordering::SeqCst) {
            eprintln!(
                "blinkengraphs: the tray took over {} s {what}; see %APPDATA%\\blinkengraphs\\crash.log",
                ANSWER.as_secs()
            );
            std::process::exit(1);
        }
    });
    let r = f();
    done.store(true, Ordering::SeqCst);
    r
}

/// How long a tray gets to start, or to save and exit.
const START: Duration = Duration::from_secs(20);
const EXIT: Duration = Duration::from_secs(20);

struct Session {
    r: BufReader<File>,
    w: File,
    tray: Hello,
    /// This command line started (or restarted) the tray.
    started: bool,
}

impl Session {
    fn ask(&mut self, req: &Request) -> Result<Response, String> {
        bounded(&format!("answering {req:?}"), || {
            ipc::ask(&mut self.r, &mut self.w, req)
        })
        .map_err(|e| format!("the tray stopped answering: {e}"))
    }

    fn status(&mut self) -> Result<Box<ipc::Status>, String> {
        match self.ask(&Request::Status)? {
            Response::Status(s) => Ok(s),
            Response::Error { message } => Err(message),
            other => Err(format!("unexpected answer {other:?}")),
        }
    }
}

pub fn run(cmd: Cmd) -> Result<(), String> {
    match cmd {
        Cmd::Start => {
            // The banner is already out; say only what changed.
            let s = connect(true)?;
            if s.started {
                println!("\nStarted the tray ({}).", s.tray.version);
            }
            Ok(())
        }
        Cmd::Status { json } => {
            let status = connect(true)?.status()?;
            print_status(&status, json);
            Ok(())
        }
        Cmd::Watch { json, every } => {
            let mut s = connect(true)?;
            let live = !json && std::io::stdout().is_terminal() && vt();
            loop {
                let status = s.status()?;
                if live {
                    // Home and clear, then redraw in place.
                    print!("\x1b[H\x1b[2J");
                } else if !json {
                    println!();
                }
                print_status(&status, json);
                let _ = std::io::stdout().flush();
                thread::sleep(every);
            }
        }
        Cmd::Version => {
            println!("blinkengraphs {}", model::VERSION);
            match connect(false) {
                Ok(s) => println!(
                    "tray {} (pid {}){}",
                    s.tray.version,
                    s.tray.pid,
                    if s.tray.build.is_empty() {
                        String::new()
                    } else {
                        format!(", build {}", s.tray.build)
                    }
                ),
                Err(e) => println!("tray: {e}"),
            }
            Ok(())
        }
        Cmd::Quit => {
            let mut s = connect(false)?;
            let pid = s.tray.pid;
            let _ = s.ask(&Request::Quit);
            drop(s);
            if wait_exit(pid, EXIT) {
                println!("blinkengraphs tray closed");
                Ok(())
            } else {
                Err(format!("the tray (pid {pid}) is still running"))
            }
        }
        Cmd::Help | Cmd::Linkcheck(_) => unreachable!("handled in main"),
    }
}

fn print_status(s: &ipc::Status, json: bool) {
    if json {
        println!("{}", serde_json::to_string(s).unwrap_or_default());
    } else {
        print!("{}", render(s));
    }
}

/// Lets `watch` redraw in place: Windows consoles take escape sequences once asked.
fn vt() -> bool {
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(h, &mut mode) != 0
            && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

fn here() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(exe.parent().map(Path::to_path_buf).unwrap_or_default())
}

/// Whether `exe` is the tray installed next to this command line.
fn sibling(exe: Option<&Path>) -> bool {
    let (Some(exe), Ok(dir)) = (exe, here()) else {
        return false;
    };
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    lower(exe) == lower(&dir.join(ipc::TRAY_EXE))
}

/// A Session with the tray, starting it when `start` and it isn't running, and replacing it
/// when it is an older one from this install.
fn connect(start: bool) -> Result<Session, String> {
    let me = Hello::me(Role::Cli);
    let mut restarted = false;
    let mut launched = false;
    loop {
        let conn = match pipe::connect(Duration::from_secs(5)) {
            Ok(c) => c,
            Err(pipe::ConnectError::NotRunning) => {
                if let Some(old) = pipe_less_tray() {
                    replace_pipe_less(old)?;
                }
                if !start && !restarted {
                    return Err("the tray is not running; run `blinkengraphs` to start it".into());
                }
                launch()?;
                launched = true;
                wait_for_pipe()?
            }
            Err(e) => return Err(e.to_string()),
        };
        let w = conn.file.try_clone().map_err(|e| e.to_string())?;
        let mut r = BufReader::new(conn.file);
        let mut w = w;
        let tray = bounded("saying hello", || ipc::greet(&mut r, &mut w, &me))
            .map_err(|e| format!("the tray did not say hello: {e}"))?;
        if conn.server_pid != tray.pid {
            return Err(format!(
                "the pipe's server is pid {} but it says it is pid {}",
                conn.server_pid, tray.pid
            ));
        }
        let mut session = Session {
            r,
            w,
            tray,
            started: launched,
        };
        match ipc::meet(&me, &session.tray, sibling(conn.server_exe.as_deref())) {
            Meeting::Proceed => return Ok(session),
            Meeting::Warn(m) => {
                eprintln!("{m}");
                return Ok(session);
            }
            Meeting::Incompatible(m) => return Err(m),
            Meeting::RestartTray if restarted => {
                return Err("the restarted tray is still older than this command line".into());
            }
            Meeting::RestartTray => {
                let (pid, old) = (session.tray.pid, session.tray.version.clone());
                eprintln!(
                    "Restarting the tray: {old} is running, {} is installed",
                    me.version
                );
                let _ = session.ask(&Request::Quit);
                drop(session);
                if !wait_exit(pid, EXIT) {
                    return Err(format!("the old tray (pid {pid}) did not exit"));
                }
                restarted = true;
            }
        }
    }
}

/// Starts the tray next to this command line, detached from this console. It inherits no
/// handles: `Command::spawn` would pass on this process's inheritable ones, and a tray holding
/// the shell's output pipe makes `$x = blinkengraphs status` wait for the tray to exit.
fn launch() -> Result<(), String> {
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };
    let exe = here()?.join(ipc::TRAY_EXE);
    if !exe.is_file() {
        return Err(format!("{} not found", exe.display()));
    }
    let app: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut cmd: Vec<u16> = format!("\"{}\"", exe.display())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let dir: Vec<u16> = here()?.as_os_str().encode_wide().chain(Some(0)).collect();
    let si = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            std::ptr::null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(format!(
            "starting {}: {}",
            exe.display(),
            std::io::Error::last_os_error()
        ));
    }
    unsafe {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    Ok(())
}

fn wait_for_pipe() -> Result<pipe::Conn, String> {
    let deadline = Instant::now() + START;
    loop {
        match pipe::connect(Duration::from_secs(2)) {
            Ok(c) => return Ok(c),
            Err(pipe::ConnectError::NotRunning) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(200))
            }
            Err(pipe::ConnectError::NotRunning) => {
                return Err("the tray started but never opened its pipe; see %APPDATA%\\blinkengraphs\\crash.log".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// A tray from before the command line (4.2 and older) has its session window but no pipe.
/// A new tray that is still starting looks the same for a moment, so wait a little first.
fn pipe_less_tray() -> Option<(u32, Option<PathBuf>)> {
    let class: Vec<u16> = "blinkengraphs-session\0".encode_utf16().collect();
    let find = || {
        let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        Some((hwnd, pid))
    };
    find()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !matches!(
            pipe::connect(Duration::ZERO),
            Err(pipe::ConnectError::NotRunning)
        ) {
            return None;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let (_, pid) = find()?;
    Some((pid, pipe::image(pid)))
}

/// Closes a pipe-less tray the way an installer's Restart Manager does, if it is this
/// install's: its executable sat where this command line, or the tray beside it, now is.
fn replace_pipe_less((pid, exe): (u32, Option<PathBuf>)) -> Result<(), String> {
    let mine = here()?;
    let ours = exe.as_deref().is_some_and(|e| {
        e.parent().is_some_and(|d| {
            d.to_string_lossy().to_lowercase() == mine.to_string_lossy().to_lowercase()
        })
    });
    let shown = exe
        .as_ref()
        .map_or("an unknown path".into(), |e| e.display().to_string());
    if !ours {
        return Err(format!(
            "an older blinkengraphs (pid {pid}, {shown}) is running without a command line; quit it from its tray menu first"
        ));
    }
    eprintln!("Replacing an older tray without a command line (pid {pid})");
    let class: Vec<u16> = "blinkengraphs-session\0".encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        PostMessageW(hwnd, WM_ENDSESSION, 1, 0);
    }
    if wait_exit(pid, EXIT) {
        Ok(())
    } else {
        Err(format!("the older tray (pid {pid}) did not exit"))
    }
}

fn wait_exit(pid: u32, within: Duration) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if p.is_null() {
            return true;
        }
        let r = WaitForSingleObject(p, within.as_millis() as u32);
        CloseHandle(p);
        r == WAIT_OBJECT_0
    }
}
