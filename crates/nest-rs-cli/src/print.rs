//! `print!`, `println!` and `eprintln!`, as this crate means them: std's end the process where no one
//! reads any more, `nestrs … | head -3`, and what a command was asked is done whole.

use std::fmt::Arguments;
use std::io::{self, ErrorKind, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};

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

macro_rules! eprintln {
    ($($text:tt)*) => {
        $crate::print::eprint(::std::format_args!("{}\n", ::std::format_args!($($text)*)))
    };
}

/// Whether the system refused to print a part of what this process says.
static REFUSED: AtomicBool = AtomicBool::new(false);

pub(crate) fn print(text: Arguments<'_>) {
    said(io::stdout().write_fmt(text));
}

pub(crate) fn print_bytes(bytes: &[u8]) {
    said(io::stdout().write_all(bytes));
}

/// Say it on stderr, whose own refusal can be said nowhere.
pub(crate) fn eprint(text: Arguments<'_>) {
    drop(io::stderr().write_fmt(text));
}

/// Say once that the system refused, unless whoever read it left.
fn said(printed: io::Result<()>) {
    if let Err(met) = printed
        && met.kind() != ErrorKind::BrokenPipe
        && !REFUSED.swap(true, Ordering::Relaxed)
    {
        eprintln!("error: cannot write to stdout: {met}");
    }
}

/// The end of a command that did all it was asked: 1 where a part of what it says was not printed.
pub(crate) fn unless_refused() -> CliResult<()> {
    said(io::stdout().flush());
    match REFUSED.load(Ordering::Relaxed) {
        true => Err(CliError::Ended(1)),
        false => Ok(()),
    }
}
