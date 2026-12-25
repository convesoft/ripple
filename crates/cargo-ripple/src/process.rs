//! Starts every tool that a command runs, and stops it if SIGINT or SIGTERM interrupts a collection.
//!
//! Signals reach the whole process, so one place holds the state for all of it. A [`Watch`] decides
//! once whether the tools share Ripple's process group or each get their own. Without one, a tool is
//! an ordinary child.

use std::fs::{self, File};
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
    Pid, PidfdFlags, Signal, getpgrp, kill_process, kill_process_group, pidfd_open,
};
use rustix::termios::tcgetpgrp;
use signal_hook::SigId;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::SignalsInfo;
use signal_hook::iterator::exfiltrator::WithOrigin;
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
    origins: Mutex<Origins>,
    /// Whether the tools share Ripple's process group, so that the terminal signals them as well.
    shares_group: bool,
}

struct Origins {
    signals: SignalsInfo<WithOrigin>,
    /// Whether the terminal sent one of them.
    terminal: bool,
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
                // Registered before the actions below, so whoever finds the signal finds its origin.
                origins: Mutex::new(Origins {
                    signals: SignalsInfo::new(SIGNALS)?,
                    terminal: false,
                }),
                shares_group: has_the_terminal(),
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

/// Whether Ripple is in the foreground of its terminal. In a group of its own, a tool would then be
/// a background job, which the terminal stops when it reads and can stop when it writes.
// @mara implements ADR-INTERRUPTION
fn has_the_terminal() -> bool {
    let own = getpgrp();
    match File::open("/dev/tty") {
        Ok(terminal) => tcgetpgrp(&terminal) == Ok(own),
        // A sandbox can lack the device while a standard stream is still the terminal.
        Err(_) => {
            tcgetpgrp(io::stdin()) == Ok(own)
                || tcgetpgrp(io::stdout()) == Ok(own)
                || tcgetpgrp(io::stderr()) == Ok(own)
        }
    }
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
    // Nextest would take keys from a terminal and change its settings. A prompt opens `/dev/tty`.
    command.stdin(Stdio::null());
    let current = slot().current.clone();
    let Some(interruption) = current else {
        return command.spawn()?.wait_with_output();
    };
    interruption.check()?;
    if !interruption.shares_group {
        command.process_group(0);
    }
    // A signal from here on is found below, since `wake` stays readable.
    let mut child = command.spawn()?;
    let process = Pid::from_child(&child);
    let exited = match pidfd_open(process, PidfdFlags::empty()) {
        Ok(exited) => exited,
        Err(error) => {
            // Nothing else could tell when to stop waiting.
            child.kill()?;
            child.wait()?;
            return Err(error.into());
        }
    };
    let tool = Tool {
        process,
        exited,
        leads_group: !interruption.shares_group,
    };
    match interruption.capture(&mut child, &tool.exited) {
        Ok(Some([stdout, stderr])) => Ok(Output {
            status: child.wait()?,
            stdout,
            stderr,
        }),
        stopped => {
            let signal = interruption.received();
            let signal = signal.map_or(Signal::TERM, |(_, signal)| signal);
            let has_signal = interruption.shares_group && interruption.is_from_terminal();
            tool.stop(signal, has_signal, grace)?;
            // No signal may follow, since the number of the process is free from here on.
            child.wait()?;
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

    /// Whether the terminal sent a signal. It then sent the same to its whole foreground group.
    fn is_from_terminal(&self) -> bool {
        let mut origins = self.origins.lock().unwrap_or_else(PoisonError::into_inner);
        let found = origins.signals.pending().any(|by| by.process.is_none());
        origins.terminal |= found;
        origins.terminal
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

/// A child that nobody has waited for yet. Until then, neither its number nor that of its group can
/// pass to a stranger.
struct Tool {
    process: Pid,
    /// Readable once the process has exited.
    exited: OwnedFd,
    leads_group: bool,
}

impl Tool {
    /// End the tool, and its whole group if it leads one. The caller waits for the child afterwards.
    /// `has_signal` says that the tool got the signal already.
    // @mara implements ADR-INTERRUPTION
    fn stop(&self, signal: Signal, has_signal: bool, grace: Duration) -> io::Result<()> {
        // Nextest kills the tests at once when it gets the signal again.
        for (limit, skip) in [(grace, has_signal), (GRACE, false)] {
            if !skip {
                self.send(signal);
            }
            if ends(&self.exited, limit)? {
                break;
            }
        }
        if !ends(&self.exited, Duration::ZERO)? {
            self.send(Signal::KILL);
        }
        if self.leads_group {
            // Cargo ends before the compilers and build scripts that it started.
            is_gone(self.process, GRACE);
            self.send(Signal::KILL);
            is_gone(self.process, GRACE);
        }
        Ok(())
    }

    /// An error means that nothing is left to signal.
    fn send(&self, signal: Signal) {
        let _ = match self.leads_group {
            true => kill_process_group(self.process, signal),
            false => kill_process(self.process, signal),
        };
    }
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
    while has_members(group) {
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Whether a process of the group still runs. A signal would also find those that have exited and
/// that nobody has waited for, such as the leader.
fn has_members(group: Pid) -> bool {
    let group = group.as_raw_nonzero().to_string();
    let Ok(processes) = fs::read_dir("/proc") else {
        return true;
    };
    processes.flatten().any(|process| {
        // Other entries have no such file, and a process can end at any time.
        let Ok(stat) = fs::read(process.path().join("stat")) else {
            return false;
        };
        let stat = String::from_utf8_lossy(&stat);
        // The name in parentheses can hold anything. The state, the parent, and the group follow.
        let mut fields = stat.rsplit(") ").next().unwrap_or_default().split(' ');
        let state = fields.next();
        !matches!(state, Some("Z" | "X")) && fields.nth(1) == Some(&*group)
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader};

    use rustix::process::{WaitId, WaitIdOptions, getpid, waitid};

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

    /// Otherwise the last signal could reach a stranger with the same number.
    // @mara verifies ADR-INTERRUPTION
    #[test]
    fn a_group_gets_its_last_signal_before_its_leader_is_waited_for() {
        // The leader ends at once. The other process has to be killed.
        let script = "(trap '' TERM; echo ready; while :; do sleep 1; done) & wait";
        let mut command = Command::new("sh");
        command.args(["-c", script]).stdout(Stdio::piped());
        let mut child = command.process_group(0).spawn().unwrap();
        let mut line = String::new();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        stdout.read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");

        let process = Pid::from_child(&child);
        let tool = Tool {
            process,
            exited: pidfd_open(process, PidfdFlags::empty()).unwrap(),
            leads_group: true,
        };
        tool.stop(Signal::TERM, false, GRACE).unwrap();
        assert!(!has_members(process));
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        let waiting = waitid(WaitId::Pid(process), options).unwrap();
        assert!(waiting.is_some_and(|status| status.terminating_signal() == Some(15)));
        child.wait().unwrap();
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
