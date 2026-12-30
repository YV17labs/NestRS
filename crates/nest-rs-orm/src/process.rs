//! The frame of a command of the ORM: its words, its signal, its console, and its last line.

use std::io::{self, Write as _};

use nest_rs_core::__private::{StopSignal, flush_console, stop_signal};
use nest_rs_core::error_message;
use nest_rs_core::logging::{LogSettings, install_console};

use crate::ended::Ended;

/// The words this process was started with, after its name.
pub(crate) fn words() -> Vec<String> {
    let words = std::env::args_os().skip(1);
    words
        .map(|word| word.to_string_lossy().into_owned())
        .collect()
}

/// Do the `work` of the command `name`, and answer the code to exit with. `refused` ends it where it
/// did nothing yet.
pub(crate) async fn run<W>(
    name: &'static str,
    refused: impl FnOnce(String) -> Ended,
    work: impl FnOnce(StopSignal) -> W,
) -> u8
where
    W: Future<Output = Result<u8, Ended>>,
{
    let signal = stop_signal(name);
    let read = LogSettings::from_env();
    let settings = read.as_ref().ok().cloned().unwrap_or_default();
    let text = install_console(&settings) && !settings.format.writes_json();
    let ran = match read {
        Ok(_) => work(signal.clone()).await,
        Err(met) => Err(refused(error_message(&met))),
    };
    let code = ran.unwrap_or_else(|ended| ended.say(text));
    // Held to the end, or the first signal would exit at once.
    drop(signal);
    code
}

/// Print `text` on stdout, after the lines the console still holds.
pub(crate) fn print(text: &str) -> io::Result<()> {
    flush_console();
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}
