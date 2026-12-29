//! What a file tells the one who reads it, beside its statements: a [`note`] each.

use nest_rs_core::__private::LineSafe;

/// `said` as a comment of its own, on its line whatever name it holds.
pub(super) fn note(said: &str) -> String {
    format!("-- {}", LineSafe(said))
}

/// `statement` as a comment, for the developer to correct.
pub(super) fn commented(statement: &str) -> String {
    let lines = statement.lines().map(|line| match line.starts_with("--") {
        true => line.to_owned(),
        false => format!("-- {line}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// That a statement holds `of` for as long as it writes each row again.
pub(super) fn rewrites(of: &str) -> String {
    note(&format!(
        "rewrites every row of {of}, which no one reads nor writes meanwhile"
    ))
}

/// That a statement holds `of` for as long as it reads it.
pub(super) fn reads(of: &str) -> String {
    note(&format!(
        "reads every row of {of}, which no one reads nor writes meanwhile"
    ))
}

/// That a statement keeps `of` from being written for as long as it reads it.
pub(super) fn reads_unwritten(of: &str) -> String {
    note(&format!(
        "reads every row of {of}, which no one writes meanwhile"
    ))
}

/// That a release still running fails on `what`, which this takes from it.
pub(super) fn stops(what: &str) -> String {
    note(&format!(
        "a release still running that reads {what} fails from the moment this is applied"
    ))
}

pub(super) const HOLDS_NONE: &str = "-- fails, and changes nothing, while a row holds none";

pub(super) const FITS: &str = "-- fails, and changes nothing, where a value does not fit";
