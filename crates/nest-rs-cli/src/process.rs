//! [`run`] and [`read`] — a command the developer waits for: Ctrl-C is its own, and the CLI ends after
//! it.

use std::io;
use std::process::{Command, ExitStatus, Output};
use std::sync::Once;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::error::{CliError, CliResult};

/// What Ctrl-C meets: no command, one that runs, or one that was given it already.
static MEETS: AtomicU8 = AtomicU8::new(ALONE);
const ALONE: u8 = 0;
const RUNS: u8 = 1;
const PRESSED: u8 = 2;

/// Run `command`, the program `named`, and answer how it ended. One that fails after a Ctrl-C ends
/// the CLI with its code: it said why.
pub(crate) fn run(command: &mut Command, named: &'static str) -> CliResult<ExitStatus> {
    waited(|| command.status(), |status| *status, named)
}

/// [`run`] `command`, and answer what it wrote where its output is piped.
pub(crate) fn read(command: &mut Command, named: &'static str) -> CliResult<Output> {
    waited(|| command.output(), |output| output.status, named)
}

fn waited<T>(
    ran: impl FnOnce() -> io::Result<T>,
    status: impl Fn(&T) -> ExitStatus,
    named: &'static str,
) -> CliResult<T> {
    hear();
    MEETS.store(RUNS, Ordering::SeqCst);
    let ended = ran();
    let met = MEETS.swap(ALONE, Ordering::SeqCst);
    let ended = ended.map_err(CliError::spawn(named))?;
    let status = status(&ended);
    // It may end of the key before the thread that hears it here is given a turn.
    let is_stopped = met == PRESSED || code(status) == INTERRUPTED;
    if is_stopped && !status.success() {
        return Err(ended_as(status));
    }
    Ok(ended)
}

/// The end of the CLI with the code of what it ran, which said why.
pub(crate) fn ended_as(status: ExitStatus) -> CliError {
    CliError::Ended(code(status))
}

/// What a shell calls the end by `SIGINT`.
const INTERRUPTED: i32 = 130;

/// Its code; for one a signal ended, what a shell would say: 128 and the signal.
fn code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status).map(|signal| 128 + signal);
    #[cfg(not(unix))]
    let signal = None;
    status.code().or(signal).unwrap_or(1)
}

/// Hear Ctrl-C from here on. Heard, and never ignored: a child would inherit that.
fn hear() {
    static HEARD: Once = Once::new();
    HEARD.call_once(|| {
        let heard = ctrlc::try_set_handler(|| {
            let runs = MEETS.compare_exchange(RUNS, PRESSED, Ordering::SeqCst, Ordering::SeqCst);
            if runs == Err(ALONE) {
                std::process::exit(INTERRUPTED);
            }
        });
        match heard {
            // Whoever started it had it ignored, as a shell does in the background: it stays so.
            Ok(()) | Err(ctrlc::Error::MultipleHandlers) => {}
            Err(met) => eprintln!("note: Ctrl-C ends `nestrs` before the command it runs: {met}"),
        }
    });
}
