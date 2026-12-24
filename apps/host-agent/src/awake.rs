//! Keeps the host awake while somebody watches.
//!
//! Keyboard and mouse input reaches the desktop through uinput and restarts
//! its idle time by itself. A gamepad does not, nor does only watching: the
//! screen would go dark and the computer to sleep in the middle of a
//! session. After a while without such input the host therefore holds
//! logind's "idle:sleep" lock.
//!
//! Only then, because the lock also stands in the way of a sleep somebody
//! asks for (logind wants an administrator's password for
//! `suspend-ignore-inhibit`): who picks "sleep" in the host's menu, through
//! the stream, has just moved the mouse, and the lock is gone.
//!
//! KDE's PowerDevil reads both parts of the lock and starts its idle time
//! anew when it goes (`powerdevilpolicyagent.cpp`, `powerdevilcore.cpp`);
//! GNOME's power plugin asks logind to suspend, which then refuses, but
//! blanks the screen by the session's own inhibitors only.
//!
//! The lock is systemd-inhibit's, around a `cat` that ends with our end of
//! its pipe: also when the host is killed.

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{RecvTimeoutError, Sender, bounded};

use crate::shared::Shared;

/// Without input for this long, the lock is taken: less than the shortest
/// idle time desktops offer (a minute).
const QUIET: Duration = Duration::from_secs(30);
/// How often that is looked at; so long the lock outlives the first input.
const CHECK: Duration = Duration::from_millis(250);

/// Held for the life of a session; dropped, the lock goes.
pub(crate) struct KeepAwake {
    _until: Sender<()>,
}

fn systemd_inhibit() -> Command {
    let mut c = Command::new("systemd-inhibit");
    c.args([
        "--what=idle:sleep",
        "--mode=block",
        "--who=Fernsicht",
        "--why=A device is watching this screen",
        "cat",
    ]);
    c
}

pub(crate) fn start(shared: &Arc<Shared>) -> Option<KeepAwake> {
    start_with(shared, QUIET, CHECK, systemd_inhibit)
}

fn start_with(
    shared: &Arc<Shared>,
    quiet: Duration,
    check: Duration,
    lock: impl Fn() -> Command + Send + 'static,
) -> Option<KeepAwake> {
    let (until, ended) = bounded::<()>(0);
    let shared = shared.clone();
    // Not one of the session's joined threads: taking and leaving a lock
    // waits for another program, ending a session must not.
    std::thread::Builder::new()
        .name("keep-awake".into())
        .spawn(move || {
            let mut held = None;
            while ended.recv_timeout(check) == Err(RecvTimeoutError::Timeout) {
                held = match (held, shared.since_input() >= quiet) {
                    (None, true) => match take(lock()) {
                        Ok(child) => Some(child),
                        Err(e) => {
                            log::info!("this computer may fall asleep during the session: {e}");
                            return;
                        }
                    },
                    (Some(child), false) => {
                        release(child);
                        None
                    }
                    (held, _) => held,
                };
            }
            held.into_iter().for_each(release);
        })
        .map_err(|e| log::warn!("keep-awake thread: {e}"))
        .ok()?;
    Some(KeepAwake { _until: until })
}

fn take(mut lock: Command) -> std::io::Result<Child> {
    let child = lock.stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
    log::debug!("no input: keeping this computer awake");
    Ok(child)
}

/// Closes the lock's pipe, on which it ends, and collects the process.
fn release(mut child: Child) {
    drop(child.stdin.take());
    match child.wait() {
        Ok(status) if !status.success() => log::info!("keeping awake: systemd-inhibit {status}"),
        Ok(_) => log::debug!("the lock against sleep is gone"),
        Err(e) => log::warn!("keeping awake: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;

    fn eventually(what: &str, f: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Stands in for systemd-inhibit: `file` exists while the lock is held.
    fn fake(file: PathBuf) -> impl Fn() -> Command + Send + 'static {
        move || {
            let mut c = Command::new("sh");
            c.args(["-c", r#"touch "$0"; cat; rm "$0""#]).arg(&file);
            c
        }
    }

    #[test]
    fn the_lock_is_held_while_there_is_no_input_and_goes_with_the_session() {
        let file = std::env::temp_dir().join(format!("fernsicht-awake-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let shared = Arc::new(crate::tests::shared());
        let quiet = Duration::from_millis(1500);
        let check = Duration::from_millis(5);
        let awake = start_with(&shared, quiet, check, fake(file.clone())).unwrap();
        eventually("no input from the start: locked", || file.exists());
        shared.note_input();
        eventually("input: released", || !file.exists());
        eventually("quiet again: locked again", || file.exists());
        drop(awake);
        eventually("session over: released", || !file.exists());
    }

    #[test]
    fn a_missing_program_ends_the_attempt() {
        let shared = Arc::new(crate::tests::shared());
        let missing = || Command::new("/nonexistent/systemd-inhibit");
        let awake = start_with(&shared, Duration::ZERO, Duration::from_millis(1), missing);
        let until = awake.unwrap()._until;
        // The thread is gone: nobody receives any more.
        eventually("gave up", || {
            matches!(
                until.try_send(()),
                Err(crossbeam_channel::TrySendError::Disconnected(()))
            )
        });
    }
}
