//! What a file tells the one who reads it, beside its statements: a [`note`] each.

use nest_rs_core::__private::LineSafe;

use super::rehearsal::Reading;

/// `said` as a comment of its own, on its line whatever name it holds.
pub(super) fn note(said: &str) -> String {
    format!("-- {}", LineSafe(said))
}

/// `statement` as a comment, for the developer to correct.
pub(super) fn commented(statement: &str) -> String {
    // Postgres ends a comment at a carriage return too.
    let lines = statement.split(['\n', '\r']);
    let lines = lines.map(|line| format!("-- {line}"));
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

/// That a release still running fails on `what`, called `name`, which this takes from it, and so
/// may each function: Postgres reads none before it runs, and the scratch database runs none.
/// `undone` says that a way down gives the name back.
pub(super) fn stops(reading: &Reading, what: &str, name: &str, undone: bool) -> Vec<String> {
    let released =
        format!("a release still running that reads {what} fails from the moment this is applied");
    let back = match undone {
        true => ", and put it back after `-- down`",
        false => "",
    };
    let functions = reading.standing.naming(name).map(|function| {
        let function = &function.name;
        format!(
            "the function {function} names {name}: where it is this one, change it in this \
             file{back}"
        )
    });
    let said = [released].into_iter().chain(functions);
    said.map(|said| note(&said)).collect()
}

/// What the line of a change says of the functions [`stops`] names in its file, empty where there
/// is none.
pub(super) fn naming(reading: &Reading, name: &str, undone: bool) -> String {
    let functions = reading.standing.naming(name);
    let functions: Vec<_> = functions.map(|function| function.name.as_str()).collect();
    let (said, them, they) = match functions[..] {
        [] => return String::new(),
        [_] => ("the function", "it", "it was"),
        _ => ("the functions", "them", "they were"),
    };
    let names = if functions.len() == 1 {
        "names"
    } else {
        "name"
    };
    let down = match undone {
        true => format!(", and `down` needs {them} as {they}"),
        false => String::new(),
    };
    let functions = functions.join(", ");
    format!("; {said} {functions} {names} {name}: change {them} in the file{down}")
}

/// That a statement fails whole on a row that `holds` what it refuses.
pub(super) fn fails(holds: &str) -> String {
    note(&format!("fails if {holds}; nothing is changed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_line_of_a_statement_leaves_its_comment() {
        let named = "ALTER TABLE \"b\n-- down\rDROP TABLE org; --\"";
        let commented = commented(named);
        assert_eq!(
            commented,
            "-- ALTER TABLE \"b\n-- -- down\n-- DROP TABLE org; --\""
        );
    }
}
