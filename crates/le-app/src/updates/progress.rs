//! A slow portable update runs before the first editor event loop. Give it
//! its own non-activating status window, with no acknowledgement to wait for.
use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use std::sync::Mutex;

/// What the status window says. A check says nothing unless it is slow. Work
/// that changes the installation says what it is doing at once.
static WORK: Mutex<Option<String>> = Mutex::new(None);
/// How far the download the window speaks of has come, in per cent.
static DONE: AtomicU8 = AtomicU8::new(NONE);
const NONE: u8 = u8::MAX;

/// Show the status window now, with this line.
pub(super) fn say(text: &str) {
    DONE.store(NONE, Ordering::Relaxed);
    *WORK.lock().unwrap() = Some(text.to_owned());
}

fn said() -> Option<String> {
    Some(line(WORK.lock().unwrap().as_deref()?, DONE.load(Ordering::Relaxed)))
}

fn line(text: &str, done: u8) -> String {
    if done == NONE { text.to_owned() } else { format!("{text} {done}%") }
}

pub(super) fn done(percent: u8) {
    DONE.store(percent, Ordering::Relaxed);
}

/// Writes through to `out`, telling `shown` what part of `total` has been written.
pub(super) struct Counted<W, F> {
    pub out: W,
    pub total: u64,
    pub written: u64,
    pub shown: F,
}

impl<W: Write, F: FnMut(u8)> Write for Counted<W, F> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let n = self.out.write(data)?;
        self.written += n as u64;
        (self.shown)((self.written * 100 / self.total.max(1)).min(100) as u8);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

pub(super) fn while_checking<T>(check: impl FnOnce() -> T) -> T {
    *WORK.lock().unwrap() = None;
    with_notice(Duration::from_secs(2), || said().is_some(), show, check)
}

fn with_notice<T>(
    delay: Duration,
    at_once: impl Fn() -> bool + Send + 'static,
    display: impl FnOnce(Receiver<()>) + Send + 'static,
    check: impl FnOnce() -> T,
) -> T {
    let (done, stop) = mpsc::channel();
    let worker = std::thread::Builder::new().name("startup status".into()).spawn(move || {
        let since = std::time::Instant::now();
        loop {
            match stop.recv_timeout(Duration::from_millis(40).min(delay)) {
                Err(RecvTimeoutError::Timeout) if since.elapsed() >= delay || at_once() => break display(stop),
                Err(RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        }
    });
    let result = check();
    // Disconnect on every outcome, including the handoff to a newer build.
    drop(done);
    if let Ok(worker) = worker {
        let _ = worker.join();
    }
    result
}

#[cfg(windows)]
fn show(stop: Receiver<()>) {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    type Handle = *mut c_void;
    #[repr(C)]
    struct Msg {
        window: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
        private: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn GetSystemMetrics(metric: i32) -> i32;
        fn PeekMessageW(msg: *mut Msg, window: Handle, min: u32, max: u32, remove: u32) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn DestroyWindow(window: Handle) -> i32;
        fn SetWindowTextW(window: Handle, text: *const u16) -> i32;
    }
    const WS_EX_TOOLWINDOW: u32 = 0x80;
    const WS_EX_NOACTIVATE: u32 = 0x08000000;
    const WS_POPUP: u32 = 0x80000000;
    const WS_VISIBLE: u32 = 0x10000000;
    const WS_DLGFRAME: u32 = 0x00400000;
    const SS_CENTER: u32 = 1;
    const SS_CENTERIMAGE: u32 = 0x200;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let class = wide("STATIC");
    let mut shown = said();
    let text = wide(shown.as_deref().unwrap_or("LlandowEditor is checking for updates..."));
    let (width, height) = (440, 88);
    // SAFETY: use only the system static control with live NUL-terminated
    // strings. This thread owns the window, its queue and its destruction.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            text.as_ptr(),
            WS_POPUP | WS_VISIBLE | WS_DLGFRAME | SS_CENTER | SS_CENTERIMAGE,
            (GetSystemMetrics(0) - width) / 2,
            (GetSystemMetrics(1) - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        if window.is_null() {
            return;
        }
        let mut msg: Msg = std::mem::zeroed();
        while matches!(stop.recv_timeout(Duration::from_millis(40)), Err(RecvTimeoutError::Timeout)) {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, 1) != 0 {
                DispatchMessageW(&msg);
            }
            let now = said();
            if now != shown {
                if let Some(line) = &now {
                    SetWindowTextW(window, wide(line).as_ptr());
                }
                shown = now;
            }
        }
        DestroyWindow(window);
    }
}

#[cfg(not(windows))]
fn show(stop: Receiver<()>) {
    use std::process::{Command, Stdio};
    let Ok(mut dialog) = Command::new("zenity")
        .args(["--progress", "--pulsate", "--no-cancel", "--title=LlandowEditor", "--text=Checking for updates..."])
        .stdin(Stdio::piped())
        .spawn()
    else {
        eprintln!("LlandowEditor is checking for updates...");
        return;
    };
    let _ = stop.recv();
    let _ = dialog.kill();
    let _ = dialog.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_says_how_far_the_download_is() {
        let mut percents = Vec::new();
        let mut out = Counted { out: Vec::new(), total: 4, written: 0, shown: |percent| percents.push(percent) };
        out.write_all(b"ab").unwrap();
        out.write_all(b"cd").unwrap();
        assert_eq!(out.out, b"abcd");
        assert_eq!(percents, [50, 100]);
        assert_eq!(line("Downloading...", 37), "Downloading... 37%");
        assert_eq!(line("Downloading...", NONE), "Downloading...");
    }
    use crate::updates::Launch;

    #[test]
    fn fast_checks_skip_the_notice() {
        let (opened, probe) = mpsc::channel();
        with_notice(Duration::from_secs(30), || false, move |_| opened.send(()).unwrap(), || {});
        assert!(probe.try_recv().is_err());
    }

    #[test]
    fn work_on_the_installation_shows_the_notice_at_once() {
        let (opened, probe) = mpsc::channel();
        with_notice(
            Duration::from_secs(600),
            || true,
            move |_| opened.send(()).unwrap(),
            || assert!(probe.recv_timeout(Duration::from_secs(60)).is_ok()),
        );
    }

    #[test]
    fn a_slow_check_dismisses_the_notice_before_returning_on_every_exit() {
        for result in [Launch::Continue, Launch::Quit("offline".into()), Launch::Restart { path: "editor".into(), version: "2".into() }] {
            let (events, probe) = mpsc::channel();
            let returned = with_notice(
                Duration::from_millis(1),
                || false,
                move |stop| {
                    events.send("opened").unwrap();
                    let _ = stop.recv();
                    events.send("closed").unwrap();
                },
                || {
                    assert_eq!(probe.recv_timeout(Duration::from_secs(60)).unwrap(), "opened");
                    &result
                },
            );
            assert_eq!(returned, &result);
            assert_eq!(probe.try_recv().unwrap(), "closed");
        }
    }
}
