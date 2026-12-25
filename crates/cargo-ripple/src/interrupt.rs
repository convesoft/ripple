//! Lets a collection end in order after SIGINT or SIGTERM, so that it removes its private files and
//! still reports a result. Signals reach the whole process, so there is one state for all of it.

use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;

use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::SignalsInfo;
use signal_hook::iterator::exfiltrator::WithOrigin;

struct State {
    /// The first signal that arrived.
    received: Option<&'static str>,
    /// The tool that runs now, or an earlier one. A descriptor never names another process.
    child: Option<OwnedFd>,
}

static STATE: Mutex<State> = Mutex::new(State {
    received: None,
    child: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// From now on, a signal no longer ends this process. It stops the current child, and [`spawn`] and
/// [`check`] fail.
// @mara implements ADR-INTERRUPTION
pub(crate) fn watch() -> io::Result<()> {
    let mut signals = SignalsInfo::<WithOrigin>::new([SIGINT, SIGTERM])?;
    thread::Builder::new().spawn(move || {
        for origin in &mut signals {
            let (name, signal) = match origin.signal {
                SIGINT => ("SIGINT", Signal::INT),
                _ => ("SIGTERM", Signal::TERM),
            };
            let mut state = state();
            state.received.get_or_insert(name);
            // The terminal signals the children too. Nextest takes a second signal as a request to
            // kill the tests at once.
            if origin.process.is_some()
                && let Some(child) = &state.child
            {
                // The child can be gone already.
                let _ = pidfd_send_signal(child, signal);
            }
        }
    })?;
    Ok(())
}

/// The name of the signal that asked this process to stop.
pub(crate) fn received() -> Option<&'static str> {
    state().received
}

/// Fail after a signal.
pub(crate) fn check() -> io::Result<()> {
    refuse(&state())
}

fn refuse(state: &State) -> io::Result<()> {
    match state.received {
        None => Ok(()),
        Some(signal) => Err(io::Error::other(format!("stopped by {signal}"))),
    }
}

/// Start a tool that a signal must also stop. Fails if a signal came first.
pub(crate) fn spawn(command: &mut Command) -> io::Result<Child> {
    // A signal waits for the lock, so it finds the child.
    let mut state = state();
    refuse(&state)?;
    let child = command.spawn()?;
    state.child = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).ok();
    Ok(child)
}
