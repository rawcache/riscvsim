//! Every way out of the interactive simulator gives the mouse and the
//! screen back. Runs the real binary in a pseudo-terminal.
#![cfg(unix)]

use std::ffi::CStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

extern "C" {
    fn posix_openpt(flags: i32) -> i32;
    fn grantpt(fd: i32) -> i32;
    fn unlockpt(fd: i32) -> i32;
    fn ptsname(fd: i32) -> *const std::ffi::c_char;
    fn setsid() -> i32;
    fn kill(pid: i32, signum: i32) -> i32;
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
}

const READ_WRITE: i32 = 2;
const LINUX: bool = cfg!(target_os = "linux");
/// TIOCSWINSZ: how large the terminal is.
const SET_SIZE: std::ffi::c_ulong = if LINUX { 0x5414 } else { 0x8008_7467 };
const MOUSE_ON: &str = "\x1b[?1000h";
const MOUSE_OFF: &str = "\x1b[?1000l";
const SCREEN_ON: &str = "\x1b[?1049h";
const SCREEN_OFF: &str = "\x1b[?1049l";

/// Clicks turned on, and the first-time pages seen.
const CLICKS: &str = "mouse=on\nwelcome=seen\n";

struct Session {
    child: Child,
    keys: File,
    seen: Arc<Mutex<Vec<u8>>>,
    home: std::path::PathBuf,
}

impl Session {
    fn start(name: &str, settings: &str) -> Self {
        let home = std::env::temp_dir().join(format!("riscvsim-exit-{name}-{}", std::process::id()));
        std::fs::create_dir_all(home.join("riscvsim")).unwrap();
        std::fs::write(home.join("riscvsim").join("tui-settings"), settings).unwrap();
        // SAFETY: plain C library calls; the descriptor is checked and owned.
        let (master, path) = unsafe {
            let fd = posix_openpt(READ_WRITE);
            assert!(fd >= 0 && grantpt(fd) == 0 && unlockpt(fd) == 0, "a pseudo-terminal");
            // The name is in a shared buffer: copy it under the lock.
            (File::from(OwnedFd::from_raw_fd(fd)), CStr::from_ptr(ptsname(fd)).to_str().unwrap().to_string())
        };
        let open = || File::options().read(true).write(true).open(&path).unwrap();
        let (screen, size) = (open(), [24u16, 80, 0, 0]);
        // SAFETY: the descriptor is open, and the size is rows, columns and two unused numbers.
        assert_eq!(unsafe { ioctl(screen.as_raw_fd(), SET_SIZE, size.as_ptr()) }, 0, "80 by 24");
        let side = || Stdio::from(open());
        let mut command = Command::new(env!("CARGO_BIN_EXE_riscvsim"));
        command.arg("tui").env("XDG_CONFIG_HOME", &home).env("TERM", "xterm-256color").env("COLORFGBG", "15;0").env("RISCVSIM_NO_UPDATE_CHECK", "1");
        command.stdin(side()).stdout(side()).stderr(side());
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                setsid();
                Ok(())
            });
        }
        let child = command.spawn().expect("riscvsim");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mut out, all) = (master.try_clone().unwrap(), seen.clone());
        std::thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(n) = out.read(&mut part) {
                if n == 0 {
                    break;
                }
                all.lock().unwrap().extend_from_slice(&part[..n]);
            }
        });
        let session = Self { child, keys: master, seen, home };
        session.wait_for("the first screen", |text| text.contains(SCREEN_ON) && text.contains("\x1b[?2026l"));
        session
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, what: &str, there: impl Fn(&str) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !there(&self.text()) {
            assert!(Instant::now() < until, "no sign of {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn send(&self, signum: i32) {
        // SAFETY: the child is ours and has not been waited for.
        assert_eq!(unsafe { kill(self.child.id() as i32, signum) }, 0);
    }

    fn ended(&mut self) -> ExitStatus {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < until, "it did not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The mouse and the screen are the terminal's again.
    fn assert_given_back(&self) {
        self.wait_for("the terminal as it was", |text| {
            let last = |on: &str, off: &str| text.rfind(off) > text.rfind(on);
            last(MOUSE_ON, MOUSE_OFF) && last(SCREEN_ON, SCREEN_OFF) && last("\x1b[?1003h", "\x1b[?1003l")
        });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

// One test, so that the pseudo-terminal names are never read at once.
#[test]
fn every_way_out_gives_the_mouse_back() {
    // Quitting.
    let mut session = Session::start("quit", CLICKS);
    assert!(session.text().contains(MOUSE_ON));
    session.keys.write_all(b"\x03").unwrap();
    assert!(session.ended().success());
    session.assert_given_back();

    // Ended from outside: hangup, interrupt, terminate.
    for signum in [1, 2, 15] {
        let mut session = Session::start(&format!("signal-{signum}"), CLICKS);
        session.send(signum);
        assert_eq!(session.ended().signal(), Some(signum));
        session.assert_given_back();
    }

    // Suspended, then back.
    let mut session = Session::start("suspend", CLICKS);
    session.send(if LINUX { 20 } else { 18 });
    session.assert_given_back();
    std::thread::sleep(Duration::from_millis(200));
    session.send(if LINUX { 18 } else { 19 });
    session.wait_for("the screen again", |text| text.rfind(MOUSE_ON) > text.rfind(MOUSE_OFF));
    session.keys.write_all(b"\x03").unwrap();
    assert!(session.ended().success());
    session.assert_given_back();

    // Unless it was turned on it is never taken, and /mouse on takes it. The
    // settings are from an earlier version, so the first-time pages come first.
    let mut session = Session::start("off", "theme=dark\n");
    session.wait_for("the first page", |text| text.contains("Which"));
    assert!(!session.text().contains(MOUSE_ON));
    session.keys.write_all(b"\x1b").unwrap();
    session.wait_for("the start screen", |text| text.contains("Browse"));
    let settings = std::fs::read_to_string(session.home.join("riscvsim").join("tui-settings")).unwrap();
    assert_eq!(settings, "theme=dark\nmotion=on\nmouse=off\nwelcome=seen\n");
    session.keys.write_all(b"/mouse on\r").unwrap();
    session.wait_for("the mouse", |text| text.rfind(MOUSE_ON) > text.rfind(MOUSE_OFF));
    session.keys.write_all(b"/mouse off\r").unwrap();
    session.wait_for("no mouse", |text| text.rfind(MOUSE_OFF) > text.rfind(MOUSE_ON));
    session.keys.write_all(b"\x03").unwrap();
    assert!(session.ended().success());
    session.assert_given_back();
}
