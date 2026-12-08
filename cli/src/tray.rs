//! Finding, starting, stopping and talking to the tray (ADR 0024).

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
    UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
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
        Cmd::Start => match open()? {
            Some(s) => {
                checked(s)?;
                println!("The tray is already running.");
                Ok(())
            }
            None => {
                let s = start()?;
                println!("Started the tray {} (pid {}).", s.tray.version, s.tray.pid);
                Ok(())
            }
        },
        Cmd::Restart => {
            if let Some(s) = open()? {
                stop(s)?;
            }
            let s = start()?;
            println!("Started the tray {} (pid {}).", s.tray.version, s.tray.pid);
            Ok(())
        }
        Cmd::Status { json } => {
            let status = running()?.status()?;
            print_status(&status, json);
            Ok(())
        }
        Cmd::Watch { json, every } => {
            let mut s = running()?;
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
        Cmd::Set { set, reset } => match update::guard(
            update::managed(),
            set.iter()
                .map(|(k, _)| k.as_str())
                .chain(reset.iter().map(String::as_str)),
        )
        .and_then(|()| open())?
        {
            Some(s) => {
                let mut s = checked(s)?;
                match s.ask(&Request::Set { set, reset })? {
                    Response::Config { .. } => {
                        println!("Saved; the tray is using it.");
                        Ok(())
                    }
                    Response::Error { message } => Err(message),
                    other => Err(format!("unexpected answer {other:?}")),
                }
            }
            None => {
                let path = config::dir().join("config.toml");
                let next = config_file(&path)?.with(&set, &reset)?;
                next.save(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                println!(
                    "Saved to {}; the tray uses it when it starts.",
                    path.display()
                );
                Ok(())
            }
        },
        Cmd::Get { keys, json } => {
            let config = match open()? {
                Some(s) => match checked(s)?.ask(&Request::Get)? {
                    Response::Config { toml } => config::Config::parse(&toml)
                        .map_err(|e| format!("the tray's settings: {e}"))?,
                    Response::Error { message } => return Err(message),
                    other => return Err(format!("unexpected answer {other:?}")),
                },
                None => config_file(&config::dir().join("config.toml"))?,
            };
            print!("{}", crate::settings_text(&config, &keys, json)?);
            Ok(())
        }
        Cmd::Version => {
            println!("blinkengraphs {}", model::VERSION);
            match open() {
                Ok(Some(s)) => println!(
                    "tray {} (pid {}){}",
                    s.tray.version,
                    s.tray.pid,
                    if s.tray.build.is_empty() {
                        String::new()
                    } else {
                        format!(", build {}", s.tray.build)
                    }
                ),
                Ok(None) => println!("tray: not running"),
                Err(e) => println!("tray: {e}"),
            }
            Ok(())
        }
        Cmd::Quit => {
            let s = open()?.ok_or("the tray isn't running")?;
            stop(s)?;
            println!("blinkengraphs tray closed");
            Ok(())
        }
        Cmd::Banner
        | Cmd::Help
        | Cmd::Linkcheck(_)
        | Cmd::Update { .. }
        | Cmd::Export(_)
        | Cmd::Probe(_)
        | Cmd::Series { .. } => {
            unreachable!("handled in main")
        }
    }
}

/// Asks any tray, whatever its version, to save and exit: Quit never changes (ADR 0024).
fn stop(mut s: Session) -> Result<(), String> {
    let pid = s.tray.pid;
    let _ = s.ask(&Request::Quit);
    drop(s);
    if wait_exit(pid, EXIT) {
        Ok(())
    } else {
        Err(format!("the tray (pid {pid}) is still running"))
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

/// The running tray, if any. Never starts one: only `start` and `restart` do (ADR 0024).
fn open() -> Result<Option<Session>, String> {
    match pipe::connect(Duration::from_secs(5)) {
        Ok(conn) => greet(conn).map(Some),
        Err(pipe::ConnectError::NotRunning) => match pipe_less_tray() {
            Some((pid, exe)) => Err(format!(
                "a blinkengraphs from before the command line (pid {pid}, {}) is running; quit it from its tray menu first",
                exe.map_or("an unknown path".into(), |e| e.display().to_string())
            )),
            None => Ok(None),
        },
        Err(e) => Err(e.to_string()),
    }
}

fn greet(conn: pipe::Conn) -> Result<Session, String> {
    let w = conn.file.try_clone().map_err(|e| e.to_string())?;
    let mut r = BufReader::new(conn.file);
    let mut w = w;
    let tray = bounded("saying hello", || {
        ipc::greet(&mut r, &mut w, &Hello::me(Role::Cli))
    })
    .map_err(|e| format!("the tray did not say hello: {e}"))?;
    if conn.server_pid != tray.pid {
        return Err(format!(
            "the pipe's server is pid {} but it says it is pid {}",
            conn.server_pid, tray.pid
        ));
    }
    Ok(Session { r, w, tray })
}

/// `s`, unless it is another version than this command line.
fn checked(s: Session) -> Result<Session, String> {
    match ipc::meet(&Hello::me(Role::Cli), &s.tray) {
        Meeting::Proceed => Ok(s),
        Meeting::Mismatch(m) => Err(m),
    }
}

/// The settings in `path`: the defaults if it doesn't exist, an error if it can't be read, so a
/// change never replaces a file someone is still fixing.
fn config_file(path: &Path) -> Result<config::Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => config::Config::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(config::Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Fails only when a tray of another version runs: commands that read History themselves
/// can run with no tray, but never beside another release's (ADR 0024).
pub fn same_version_if_running() -> Result<(), String> {
    match open()? {
        Some(s) => checked(s).map(drop),
        None => Ok(()),
    }
}

/// The running tray of this version, for commands that read or change what it does.
fn running() -> Result<Session, String> {
    checked(open()?.ok_or("the tray isn't running; run `blinkengraphs start`")?)
}

/// Starts the tray next to this command line and waits until it answers.
fn start() -> Result<Session, String> {
    launch()?;
    checked(greet(wait_for_pipe()?)?)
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
