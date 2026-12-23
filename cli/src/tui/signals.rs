//! Requests from outside to stop or to end. The terminal has to be put back
//! first, or the shell would get mouse reports and an empty screen.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request {
    /// Stop until the shell says to go on.
    Suspend,
    /// End with this signal.
    End(i32),
}

#[cfg(unix)]
mod unix {
    use super::Request;
    use std::sync::atomic::{AtomicI32, Ordering};

    static ASKED: AtomicI32 = AtomicI32::new(0);
    const HANGUP: i32 = 1;
    const INTERRUPT: i32 = 2;
    const TERMINATE: i32 = 15;
    const USUAL: usize = 0;
    const SUSPEND: i32 = if cfg!(target_os = "linux") { 20 } else { 18 };
    const STOP: i32 = if cfg!(target_os = "linux") { 19 } else { 17 };

    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
        fn raise(signum: i32) -> i32;
    }

    extern "C" fn note(signum: i32) {
        ASKED.store(signum, Ordering::Relaxed);
    }

    /// Notice the signals from now on.
    pub fn watch() {
        for signum in [HANGUP, INTERRUPT, TERMINATE, SUSPEND] {
            // SAFETY: `note` is async-signal-safe (a single atomic store).
            unsafe {
                signal(signum, note as extern "C" fn(i32) as usize);
            }
        }
    }

    pub fn asked() -> Option<Request> {
        match ASKED.swap(0, Ordering::Relaxed) {
            0 => None,
            SUSPEND => Some(Request::Suspend),
            other => Some(Request::End(other)),
        }
    }

    /// Do what was asked. Suspending returns once the program goes on.
    pub fn obey(request: Request) {
        let signum = match request {
            // The real stop: it also works where there is no job control.
            Request::Suspend => STOP,
            Request::End(signum) => signum,
        };
        // SAFETY: plain calls into the C library with valid signal numbers.
        unsafe {
            if signum != STOP {
                signal(signum, USUAL);
            }
            raise(signum);
        }
    }
}

#[cfg(not(unix))]
mod other {
    use super::Request;
    pub fn watch() {}
    pub fn asked() -> Option<Request> {
        None
    }
    pub fn obey(_: Request) {}
}

#[cfg(not(unix))]
pub use other::{asked, obey, watch};
#[cfg(unix)]
pub use unix::{asked, obey, watch};
