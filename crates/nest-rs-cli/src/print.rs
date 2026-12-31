//! `print!` and `println!`, as this crate means them: std's end the process where no one
//! reads any more, `nestrs … | head -3`, and what a command was asked is done whole.

use std::fmt::Arguments;
use std::io::{self, ErrorKind, Write as _};
use std::sync::OnceLock;

use crate::error::{CliError, CliResult};

macro_rules! print {
    ($($text:tt)*) => { $crate::print::print(::std::format_args!($($text)*)) };
}

macro_rules! println {
    () => { print!("\n") };
    ($($text:tt)*) => {
        $crate::print::print(::std::format_args!("{}\n", ::std::format_args!($($text)*)))
    };
}

/// Why the system first refused to print a part of what this process says.
static REFUSED: OnceLock<io::Error> = OnceLock::new();

pub(crate) fn print(text: Arguments<'_>) {
    said(io::stdout().write_fmt(text));
}

/// A reader who left has read what it wanted.
fn said(printed: io::Result<()>) {
    if let Err(met) = printed
        && met.kind() != ErrorKind::BrokenPipe
    {
        REFUSED.get_or_init(|| met);
    }
}

/// The end of a command that did all it was asked: a failure where the system refused to
/// print a part of what it says.
pub(crate) fn unless_refused() -> CliResult<()> {
    said(io::stdout().flush());
    match REFUSED.get() {
        Some(met) => Err(CliError::Anyhow(anyhow::anyhow!(
            "cannot write to stdout: {met}"
        ))),
        None => Ok(()),
    }
}
