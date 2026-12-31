//! A command the developer waits for, and the signal that stops them both. Where nothing follows the
//! command, it takes the place of the CLI: [`replaced_by`]. Else the CLI ends after it, and does no
//! more: [`run`] and [`read`].

use std::io::{self, Read as _, Seek as _, Write as _};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use signal_hook::consts::signal;
use signal_hook::flag;

use crate::error::{CliError, CliResult};

/// How long a command that ended, or a signal that came, waits to be seen.
const TURN: Duration = Duration::from_millis(20);

/// Each signal that asks for the end, and what a shell calls that end.
const STOPS: &[(i32, i32)] = &[
    #[cfg(unix)]
    (signal::SIGHUP, 129),
    (signal::SIGINT, 130),
    #[cfg(unix)]
    (signal::SIGQUIT, 131),
    (signal::SIGTERM, 143),
];

/// The stop signals this process hears. Heard, and never ignored: a child would inherit that.
struct Heard {
    /// Whether one ends the CLI at once: it runs no command, and writes nothing.
    alone: Arc<AtomicBool>,
    /// The code the last one asks for, until it is read; 0 for none.
    came: Arc<AtomicUsize>,
    /// The code the first one asked for.
    first: OnceLock<i32>,
}

static HEARD: LazyLock<Heard> = LazyLock::new(|| {
    let heard = Heard {
        alone: Arc::new(AtomicBool::new(true)),
        came: Arc::default(),
        first: OnceLock::new(),
    };
    for &(signal, code) in STOPS {
        let ends = flag::register_conditional_shutdown(signal, code, Arc::clone(&heard.alone));
        let kept = ends.and_then(|_| {
            flag::register_usize(
                signal,
                Arc::clone(&heard.came),
                code.unsigned_abs() as usize,
            )
        });
        if let Err(met) = kept {
            eprintln!("note: a signal ends `nestrs` before the command it runs: {met}");
        }
    }
    heard
});

impl Heard {
    /// The code the one that came since the last look asks for.
    fn taken(&self) -> Option<i32> {
        let code = i32::try_from(self.came.swap(0, Ordering::SeqCst)).unwrap_or_default();
        (code != 0).then(|| {
            self.first.get_or_init(|| code);
            code
        })
    }
}

/// The end a signal asks for, where one came.
pub(crate) fn unless_stopped() -> CliResult<()> {
    HEARD.taken();
    let code = HEARD.first.get();
    code.map_or(Ok(()), |code| Err(CliError::Ended(*code)))
}

/// Begin to write, unless a signal came. One that comes from here on ends the CLI once it did all it
/// was asked: nothing is left half written.
pub(crate) fn hold() -> CliResult<()> {
    HEARD.alone.store(false, Ordering::SeqCst);
    unless_stopped()
}

/// Have `command`, the program `named`, take the place of the CLI: its signals, its code and its
/// terminal are its own. It answers why it could not.
pub(crate) fn replaced_by(command: &mut Command, named: &'static str) -> CliError {
    drop(io::stdout().flush());
    #[cfg(unix)]
    let ended = CliError::spawn(named)(std::os::unix::process::CommandExt::exec(command));
    #[cfg(not(unix))]
    let ended = run(command, named).map_or_else(|met| met, ended_as);
    ended
}

/// Run `command`, the program `named`, and answer how it ended. Where a signal came, the CLI ends as it
/// asked, whatever the command did.
pub(crate) fn run(command: &mut Command, named: &'static str) -> CliResult<ExitStatus> {
    let alone = HEARD.alone.swap(false, Ordering::SeqCst);
    unless_stopped()?;
    let ended = waited(command);
    HEARD.alone.store(alone, Ordering::SeqCst);
    let status = ended.map_err(CliError::spawn(named))?;
    unless_stopped().map(|()| status)
}

/// [`run`] `command`, and answer what it wrote on its output.
pub(crate) fn read(command: &mut Command, named: &'static str) -> CliResult<(ExitStatus, String)> {
    let mut read = || {
        // A pipe is read or fills, and this waits.
        let output = tempfile::tempfile()?;
        command.stdout(output.try_clone()?);
        Ok(output)
    };
    let mut output = read().map_err(CliError::spawn(named))?;
    let status = run(command, named)?;
    let mut said = Vec::new();
    let read = output.rewind().and_then(|()| output.read_to_end(&mut said));
    read.map_err(CliError::spawn(named))?;
    Ok((status, String::from_utf8_lossy_owned(said)))
}

fn waited(command: &mut Command) -> io::Result<ExitStatus> {
    let mut child = command.spawn()?;
    let mut presses = 0;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if let Some(code) = HEARD.taken() {
            presses += 1;
            // The terminal gave the command its first Ctrl-C. It hears nothing of what the CLI alone is
            // sent, and may not hear a second.
            if code != 130 || presses > 1 {
                end(&mut child)?;
            }
        }
        std::thread::sleep(TURN);
    }
}

/// Ask `child` to end.
fn end(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process};
        Ok(kill_process(Pid::from_child(child), Signal::TERM)?)
    }
    #[cfg(not(unix))]
    child.kill()
}

/// The end of the CLI with the code of what it ran, which said why: for one a signal ended, what a
/// shell would say, 128 and the signal.
pub(crate) fn ended_as(status: ExitStatus) -> CliError {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status).map(|signal| 128 + signal);
    #[cfg(not(unix))]
    let signal = None;
    CliError::Ended(status.code().or(signal).unwrap_or(1))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_written_once_a_signal_came_however_long_ago() {
        // It ends by the signal this process passes on to it.
        let mut command = Command::new("sh");
        command.args(["-c", "kill -TERM $PPID; exec sleep 300"]);
        let ran = run(&mut command, "sh");
        assert!(matches!(ran, Err(CliError::Ended(143))), "{ran:?}");
        let held = hold();
        assert!(matches!(held, Err(CliError::Ended(143))), "{held:?}");
    }
}
