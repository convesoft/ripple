//! Runs a command that could wait for a pipe forever.

use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

/// Fail if the command does not end by itself.
pub fn bounded(mut command: Command) -> Output {
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command.spawn().unwrap();
    let process = Pid::from_child(&child);
    let (done, ended) = mpsc::channel();
    let waiting = std::thread::spawn(move || {
        let output = child.wait_with_output().unwrap();
        let _ = done.send(());
        output
    });
    if ended.recv_timeout(Duration::from_secs(120)).is_err() {
        // SIGTERM lets the command stop its own tools first.
        for signal in [Signal::TERM, Signal::KILL] {
            let _ = kill_process(process, signal);
            if ended.recv_timeout(Duration::from_secs(20)).is_ok() {
                break;
            }
        }
        panic!("the command did not end");
    }
    waiting.join().unwrap()
}
