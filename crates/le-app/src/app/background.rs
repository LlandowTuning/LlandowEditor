//! Work that runs off the UI thread and hands back one answer.
//!
//! [`Background::spawn`] runs a closure on a named thread and wakes the window
//! when it is done; [`Background::poll`] takes the answer once it has arrived.
//! A thread that could not be started and a worker that panicked both arrive as
//! a [`Failed`] answer, so a job always finishes. The panic hook still runs
//! before a panic is caught here, so `crash.log` and the crash report are kept
//! as before. Dropping a `Background` drops only the receiving end: the worker
//! runs on and its answer is thrown away.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use eframe::egui;

/// Why a background job has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failed {
    /// The thread could not be started, with the reason the system gave.
    NotStarted(String),
    /// The worker stopped without an answer (it panicked).
    Stopped,
}

impl Failed {
    /// What to tell the user: `stopped` when the worker stopped without an answer.
    pub(crate) fn message(&self, stopped: &str) -> String {
        match self {
            Failed::NotStarted(why) => format!("Could not start the work. {why}"),
            Failed::Stopped => stopped.to_owned(),
        }
    }
}

/// One answer, worked out on another thread.
pub(crate) struct Background<T> {
    rx: Receiver<Result<T, Failed>>,
}

impl<T> std::fmt::Debug for Background<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Background")
    }
}

impl<T: Send + 'static> Background<T> {
    /// Run `work` on a thread called `name` and repaint `ctx` when it is done.
    pub(crate) fn spawn(ctx: &egui::Context, name: impl Into<String>, work: impl FnOnce() -> T + Send + 'static) -> Self {
        Self::start(Some(ctx.clone()), name, work)
    }

    /// As [`spawn`](Self::spawn), with a window to repaint only when there is one.
    pub(crate) fn start(repaint: Option<egui::Context>, name: impl Into<String>, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let worker = tx.clone();
        let wake = repaint.clone();
        #[cfg(test)]
        let pending = Pending::new();
        let started = std::thread::Builder::new().name(name.into()).spawn(move || {
            // Counted until the answer can be taken and the window has been woken.
            #[cfg(test)]
            let _pending = pending;
            let answer = catch_unwind(AssertUnwindSafe(work)).map_err(|_| Failed::Stopped);
            if worker.send(answer).is_ok()
                && let Some(ctx) = wake
            {
                ctx.request_repaint();
            }
        });
        if let Err(e) = started {
            refused(&tx, e.to_string(), repaint.as_ref());
        }
        Self { rx }
    }
}

#[cfg(test)]
thread_local! {
    /// Jobs started from this thread, so from this test, that have not yet answered.
    static PENDING: std::sync::Arc<std::sync::atomic::AtomicUsize> = Default::default();
}

/// One unanswered job, counted until dropped (tests).
#[cfg(test)]
struct Pending(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[cfg(test)]
impl Pending {
    fn new() -> Self {
        let count = PENDING.with(Clone::clone);
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self(count)
    }
}

#[cfg(test)]
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How many jobs started from this thread have not yet answered (tests).
#[cfg(test)]
pub(crate) fn pending_jobs() -> usize {
    PENDING.with(|count| count.load(std::sync::atomic::Ordering::SeqCst))
}

/// Answer a job whose thread could not be started, and wake the window to show it.
fn refused<T>(tx: &Sender<Result<T, Failed>>, why: String, repaint: Option<&egui::Context>) {
    let _ = tx.send(Err(Failed::NotStarted(why)));
    if let Some(ctx) = repaint {
        ctx.request_repaint();
    }
}

impl<T> Background<T> {
    /// The answer if it has arrived. Asked again after that, it is [`Failed::Stopped`].
    pub(crate) fn poll(&self) -> Option<Result<T, Failed>> {
        match self.rx.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Failed::Stopped)),
        }
    }

    /// Wait up to `timeout` for the answer (tests).
    #[cfg(test)]
    pub(crate) fn wait(&self, timeout: std::time::Duration) -> Option<Result<T, Failed>> {
        match self.rx.recv_timeout(timeout) {
            Ok(answer) => Some(answer),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Some(Err(Failed::Stopped)),
        }
    }

    /// A job that has already answered `value` (tests).
    #[cfg(test)]
    pub(crate) fn finished(value: T) -> Self {
        let (tx, rx) = channel();
        let _ = tx.send(Ok(value));
        Self { rx }
    }

    /// A job that answers when the returned [`Reply`] sends (tests).
    #[cfg(test)]
    pub(crate) fn waiting() -> (Self, Reply<T>) {
        let (tx, rx) = channel();
        (Self { rx }, Reply(tx))
    }
}

impl<T> Background<Result<T, String>> {
    /// The answer if it has arrived, with a failed job as an error that says
    /// `stopped` when the worker stopped without an answer.
    pub(crate) fn answer(&self, stopped: &str) -> Option<Result<T, String>> {
        self.poll().map(|answer| answer.unwrap_or_else(|failed| Err(failed.message(stopped))))
    }
}

/// The sending end of a [`Background::waiting`] job (tests).
#[cfg(test)]
pub(crate) struct Reply<T>(Sender<Result<T, Failed>>);

#[cfg(test)]
impl<T> Reply<T> {
    /// Answer the job; an error if it was dropped.
    pub(crate) fn send(&self, value: T) -> Result<(), std::sync::mpsc::SendError<T>> {
        self.0.send(Ok(value)).map_err(|e| match e.0 {
            Ok(value) => std::sync::mpsc::SendError(value),
            Err(_) => unreachable!("only answers are sent"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    const LONG: Duration = Duration::from_secs(10);

    fn counted() -> (egui::Context, Arc<AtomicUsize>) {
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        ctx.set_request_repaint_callback(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        (ctx, count)
    }

    #[test]
    fn delivers_the_answer_on_a_named_thread_and_repaints() {
        let (ctx, repaints) = counted();
        let job = Background::spawn(&ctx, "lt-test-job", || std::thread::current().name().map(str::to_owned));
        assert_eq!(job.wait(LONG), Some(Ok(Some("lt-test-job".to_owned()))));
        // The worker sends the answer, requests a repaint, then drops the sender.
        // Wait for disconnection before checking the repaint and polling again.
        assert_eq!(job.wait(LONG), Some(Err(Failed::Stopped)));
        assert!(repaints.load(Ordering::SeqCst) > 0);
        assert_eq!(job.poll(), Some(Err(Failed::Stopped)));
    }

    #[test]
    fn a_panic_is_a_stopped_answer() {
        let job: Background<u8> = Background::start(None, "lt-test-panic", || panic!("on purpose"));
        assert_eq!(job.wait(LONG), Some(Err(Failed::Stopped)));
    }

    #[test]
    fn waits_without_an_answer_until_one_arrives() {
        let (job, reply) = Background::<u8>::waiting();
        assert_eq!(job.poll(), None);
        reply.send(7).unwrap();
        assert_eq!(job.poll(), Some(Ok(7)));
        assert_eq!(Background::finished(3).poll(), Some(Ok(3)));
    }

    /// Signals when it is dropped, wherever that happens.
    struct Dropped(Sender<()>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[test]
    fn a_dropped_job_lets_the_worker_finish_without_a_repaint() {
        let (ctx, repaints) = counted();
        let (go, wait) = channel::<()>();
        let (done, finished) = channel();
        let job = Background::spawn(&ctx, "lt-test-dropped", move || {
            wait.recv_timeout(LONG).unwrap();
            Dropped(done)
        });
        drop(job);
        go.send(()).unwrap();
        finished.recv_timeout(LONG).expect("the worker finished and dropped its answer");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(repaints.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_thread_that_did_not_start_is_an_answer_and_a_repaint() {
        let (ctx, repaints) = counted();
        let (tx, rx) = channel();
        refused::<u8>(&tx, "no threads left".into(), Some(&ctx));
        let job = Background { rx };
        let answer = job.poll().unwrap().unwrap_err();
        assert_eq!(answer, Failed::NotStarted("no threads left".into()));
        assert_eq!(answer.message("stopped"), "Could not start the work. no threads left");
        assert_eq!(repaints.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn answers_flatten_an_inner_error() {
        assert_eq!(Background::<Result<u8, String>>::finished(Err("no".into())).answer("stopped"), Some(Err("no".into())));
        let (job, reply) = Background::<Result<u8, String>>::waiting();
        assert_eq!(job.answer("stopped"), None);
        drop(reply);
        assert_eq!(job.answer("stopped"), Some(Err("stopped".into())));
    }
}
