//! Starts every tool that a command runs, and stops it if SIGINT or SIGTERM interrupts a collection.
//!
//! Signals reach the whole process, so one place holds the state for all of it. While a [`Watch`]
//! exists, each tool runs in a process group of its own. Without one, a tool is an ordinary child.

use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::{AsFd as _, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{
    Pid, PidfdFlags, Signal, kill_process_group, pidfd_open, test_kill_process_group,
};
use signal_hook::SigId;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::{flag, low_level};

const SIGNALS: [i32; 2] = [SIGINT, SIGTERM];

/// How long a tool may take to end after a signal.
pub(crate) const GRACE: Duration = Duration::from_secs(2);

/// Nextest gives the tests 10 seconds before it kills them. Only nextest can reach them, since each
/// has a process group of its own.
pub(crate) const NEXTEST_GRACE: Duration = Duration::from_secs(12);

struct Slot {
    /// Whether the handler that reads [`UNWATCHED`] is installed. Once is enough.
    prepared: bool,
    current: Option<Arc<Interruption>>,
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    prepared: false,
    current: None,
});

/// Whether a signal ends this process, as it does without a handler.
static UNWATCHED: AtomicBool = AtomicBool::new(true);

fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// While this exists, a signal does not end this process. It stops the tools that run, and
/// [`output`], [`run`] and [`check`] fail.
pub(crate) struct Watch {
    interruption: Arc<Interruption>,
    actions: Vec<SigId>,
}

struct Interruption {
    /// The number of the signal, or 0. The handler itself sets it, so no signal goes unnoticed.
    signal: Arc<AtomicUsize>,
    /// Readable after a signal. Nobody reads it, so it wakes every thread that waits for a tool.
    wake: UnixStream,
}

impl Watch {
    /// Fails if another collection runs in this process.
    // @mara implements ADR-INTERRUPTION
    pub fn start() -> io::Result<Self> {
        prepare()?;
        let (wake, waker) = UnixStream::pair()?;
        let mut watch = Self {
            interruption: Arc::new(Interruption {
                signal: Arc::default(),
                wake,
            }),
            actions: Vec::new(),
        };
        for signal in SIGNALS {
            let received = Arc::clone(&watch.interruption.signal);
            // Actions run in this order, so whoever wakes up finds the signal.
            let actions = &mut watch.actions;
            actions.push(flag::register_usize(
                signal,
                received,
                signal.unsigned_abs() as usize,
            )?);
            actions.push(low_level::pipe::register(signal, waker.try_clone()?)?);
        }
        // An error below drops this lock first, which the watch needs to end.
        let mut slot = slot();
        if slot.current.is_some() {
            let error = "another collection runs in this process";
            return Err(io::Error::other(error));
        }
        UNWATCHED.store(false, Ordering::SeqCst);
        slot.current = Some(Arc::clone(&watch.interruption));
        Ok(watch)
    }

    /// The name of the signal that asked this process to stop.
    pub fn received(&self) -> Option<&'static str> {
        self.interruption.received().map(|(name, _)| name)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut slot = slot();
        // A failed start can leave the watch of another collection in place.
        if let Some(current) = &slot.current
            && Arc::ptr_eq(current, &self.interruption)
        {
            slot.current = None;
        }
        if slot.current.is_none() {
            UNWATCHED.store(true, Ordering::SeqCst);
        }
        for action in self.actions.drain(..) {
            low_level::unregister(action);
        }
    }
}

/// Keep the usual effect of the signals while no [`Watch`] exists. This handler has to come before
/// those of a watch. It could otherwise run after they have woken a thread that ends the watch.
fn prepare() -> io::Result<()> {
    let mut slot = slot();
    if !slot.prepared {
        for signal in SIGNALS {
            flag::register_conditional_default(signal, &UNWATCHED)?;
        }
        slot.prepared = true;
    }
    Ok(())
}

/// Fail after a signal.
pub(crate) fn check() -> io::Result<()> {
    let current = slot().current.clone();
    current.map_or(Ok(()), |interruption| interruption.check())
}

/// Run a tool and capture both of its output streams.
pub(crate) fn output(command: &mut Command) -> io::Result<Output> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    run(command, GRACE)
}

/// Run a tool with the output streams that the command names. The result holds those that are
/// pipes. After a signal, the tool has `grace` to end before it gets the signal again.
// @mara implements ADR-INTERRUPTION
pub(crate) fn run(command: &mut Command, grace: Duration) -> io::Result<Output> {
    // A tool in the background of a terminal would stop if it read from there.
    command.stdin(Stdio::null());
    let current = slot().current.clone();
    let Some(interruption) = current else {
        return command.spawn()?.wait_with_output();
    };
    interruption.check()?;
    // A signal from here on is found below, since `wake` stays readable.
    let mut child = command.process_group(0).spawn()?;
    let group = Pid::from_child(&child);
    let exited = match pidfd_open(group, PidfdFlags::empty()) {
        Ok(exited) => exited,
        Err(error) => {
            // Nothing else could tell when to stop waiting.
            let _ = kill_process_group(group, Signal::KILL);
            child.wait()?;
            return Err(error.into());
        }
    };
    match interruption.capture(&mut child, &exited) {
        Ok(Some([stdout, stderr])) => Ok(Output {
            status: child.wait()?,
            stdout,
            stderr,
        }),
        stopped => {
            let signal = interruption.received();
            let signal = signal.map_or(Signal::TERM, |(_, signal)| signal);
            stop(&mut child, group, &exited, signal, grace)?;
            stopped?;
            Err(interruption
                .check()
                .err()
                .unwrap_or_else(|| io::Error::other("the tool was stopped without a signal")))
        }
    }
}

impl Interruption {
    fn received(&self) -> Option<(&'static str, Signal)> {
        match i32::try_from(self.signal.load(Ordering::SeqCst)) {
            Ok(SIGINT) => Some(("SIGINT", Signal::INT)),
            Ok(SIGTERM) => Some(("SIGTERM", Signal::TERM)),
            _ => None,
        }
    }

    fn check(&self) -> io::Result<()> {
        match self.received() {
            None => Ok(()),
            Some((name, _)) => Err(io::Error::other(format!("stopped by {name}"))),
        }
    }

    /// Read the captured streams until the child has exited and they end. `None` after a signal.
    fn capture(&self, child: &mut Child, exited: &OwnedFd) -> io::Result<Option<[Vec<u8>; 2]>> {
        let mut texts = [Vec::new(), Vec::new()];
        let mut pipes = [
            child.stdout.take().map(OwnedFd::from),
            child.stderr.take().map(OwnedFd::from),
        ]
        .map(|pipe| pipe.map(File::from));
        let mut running = true;
        let mut buffer = vec![0; 1 << 16];
        while running || pipes.iter().any(Option::is_some) {
            let mut files = vec![PollFd::new(&self.wake, PollFlags::IN)];
            files.extend(running.then(|| PollFd::new(exited, PollFlags::IN)));
            let open = pipes.iter().flatten();
            files.extend(open.map(|pipe| PollFd::new(pipe, PollFlags::IN)));
            match poll(&mut files, None) {
                Err(Errno::INTR) => continue,
                result => result?,
            };
            let ready: Vec<_> = files
                .iter()
                .map(|file| !file.revents().is_empty())
                .collect();
            // The same order as above.
            let mut ready = ready.into_iter();
            if ready.next() == Some(true) {
                return Ok(None);
            }
            if running {
                running = ready.next() == Some(false);
            }
            for (pipe, text) in pipes.iter_mut().zip(&mut texts) {
                let Some(file) = pipe else { continue };
                if ready.next() != Some(true) {
                    continue;
                }
                match file.read(&mut buffer) {
                    Ok(0) => *pipe = None,
                    Ok(length) => text.extend_from_slice(&buffer[..length]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(Some(texts))
    }
}

/// End a whole process group. The group keeps its number until its last process is gone, so no
/// signal can reach a stranger.
fn stop(
    child: &mut Child,
    group: Pid,
    exited: &OwnedFd,
    signal: Signal,
    grace: Duration,
) -> io::Result<()> {
    // Nextest kills the tests at once when it gets the signal again.
    for limit in [grace, GRACE] {
        // An error means that the group is gone.
        let _ = kill_process_group(group, signal);
        if ends(exited, limit)? {
            break;
        }
    }
    if !ends(exited, Duration::ZERO)? {
        let _ = kill_process_group(group, Signal::KILL);
    }
    child.wait()?;
    // Cargo ends before the compilers and build scripts that it started.
    if !is_gone(group, GRACE) {
        let _ = kill_process_group(group, Signal::KILL);
        is_gone(group, GRACE);
    }
    Ok(())
}

/// Whether the process ends within the limit.
fn ends(exited: &OwnedFd, limit: Duration) -> io::Result<bool> {
    let end = Instant::now() + limit;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(io::Error::other)?;
        match poll(
            &mut [PollFd::new(&exited.as_fd(), PollFlags::IN)],
            Some(&left),
        ) {
            Ok(ready) => return Ok(ready > 0),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// Whether every process of the group ends within the limit. No descriptor stands for a group.
fn is_gone(group: Pid, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while test_kill_process_group(group) != Err(Errno::SRCH) {
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

#[cfg(test)]
mod tests {
    use rustix::process::{getpid, kill_process};

    use super::*;

    // @mara verifies ADR-INTERRUPTION
    #[test]
    fn a_signal_affects_only_the_collection_that_it_interrupts() {
        check().unwrap();
        for signal in [Signal::INT, Signal::TERM] {
            let watch = Watch::start().unwrap();
            assert!(Watch::start().is_err());
            assert!(
                run(&mut Command::new("true"), GRACE)
                    .unwrap()
                    .status
                    .success()
            );
            kill_process(getpid(), signal).unwrap();
            // The kernel can choose another thread for the handler.
            while watch.received().is_none() {
                thread::yield_now();
            }
            assert!(check().is_err());
            assert!(output(&mut Command::new("true")).is_err());
        }
        assert!(output(&mut Command::new("true")).unwrap().status.success());
    }

    #[test]
    fn a_tool_can_fill_both_streams() {
        let _watch = Watch::start().unwrap();
        let script = "head -c 300000 /dev/zero >&2; head -c 200000 /dev/zero; exit 3";
        let output = output(Command::new("sh").args(["-c", script])).unwrap();
        assert_eq!(
            (output.stdout.len(), output.stderr.len()),
            (200_000, 300_000)
        );
        assert_eq!(output.status.code(), Some(3));
    }
}
