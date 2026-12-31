//! `print!` and `println!`, as this crate means them: std's end the process where no one reads any more,
//! `nestrs … | head -3`, and what a command was asked is done whole.

use std::fmt::Arguments;
use std::io::{self, ErrorKind, Write as _};

/// Print `text`, unless whoever read it left.
pub(crate) fn print(text: Arguments<'_>) {
    let printed = io::stdout().write_fmt(text);
    if let Err(met) = printed
        && met.kind() != ErrorKind::BrokenPipe
    {
        eprintln!("note: what this says was not printed: {met}");
    }
}

macro_rules! print {
    ($($text:tt)*) => { $crate::print::print(::std::format_args!($($text)*)) };
}

macro_rules! println {
    () => { print!("\n") };
    ($($text:tt)*) => {
        $crate::print::print(::std::format_args!("{}\n", ::std::format_args!($($text)*)))
    };
}
