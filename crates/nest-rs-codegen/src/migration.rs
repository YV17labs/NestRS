//! One migration file: what applies it, then the line `-- down` and what
//! undoes it, or `-- cannot be undone: <why>`.

use crate::sql::{SqlComment, SqlStatement, read_sql};

const OUTSIDE: &str = "-- outside a transaction";
const DOWN: &str = "-- down";
const NEVER: &str = "-- cannot be undone:";
const TO_WRITE: &str = "-- to write:";
const REPLACES: &str = "-- replaces";

/// The variable under which `migrations!` lists a file with a line left to write, for a binary that
/// answers `status` alone. `nestrs g migration <name> --remove` sets it on the `cargo` it runs, and no
/// one else does.
#[expect(
    clippy::disallowed_methods,
    reason = "a macro reads the process that compiles, before any config: `nestrs` and it agree on the name"
)]
pub fn unfinished_variable() -> String {
    let prefix = std::env::var("NESTRS_ENV_PREFIX").unwrap_or_default();
    let prefix = if prefix.is_empty() { "NESTRS" } else { &prefix };
    format!("{prefix}_UNFINISHED_MIGRATIONS")
}

/// A migration file, cut in its two parts.
#[derive(Clone, Debug)]
pub struct MigrationFile {
    /// Its first line is `-- outside a transaction`, which holds for both parts.
    pub outside: bool,
    /// Each migration it stands for, named by a line `-- replaces <name>` above its SQL.
    pub replaces: Vec<String>,
    /// What applies it.
    pub up: MigrationPart,
    /// What undoes it.
    pub down: MigrationDown,
}

/// One part of a file, as written.
#[derive(Clone, Debug)]
pub struct MigrationPart {
    /// Its text, comments included.
    pub sql: String,
    /// The file's line it begins on, from 1.
    pub line: usize,
    /// Each statement's first byte in `sql`, and the byte after its last.
    pub statements: Vec<(usize, usize)>,
}

/// How a migration is undone.
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2, matched by nest-rs-orm-macros"
)]
#[derive(Clone, Debug)]
pub enum MigrationDown {
    /// By this SQL; one holding no statement means there is nothing to undo.
    Sql(MigrationPart),
    /// Never.
    Never {
        /// What whoever runs `down` reads.
        why: String,
    },
}

impl MigrationFile {
    /// Cut `text`, or say what makes it no migration, as the end of a sentence
    /// beginning with the migration's name.
    pub fn read(text: &str) -> Result<Self, String> {
        let file = &as_written(text);
        let (statements, comments) = read_sql(file);
        let said = |c: &SqlComment| c.said(file);

        if let Some((c, what)) = to_write(file, &comments) {
            return Err(format!(
                "still has a line to write, line {}: {}",
                line_of(file, c.start),
                what.trim()
            ));
        }
        let first = statements.first().map_or(file.len(), |one| one.start);
        let mut replaces: Vec<String> = Vec::new();
        for (c, names) in replacing(file, &comments) {
            let line = line_of(file, c.start);
            if c.start > first {
                return Err(format!(
                    "line {line}: `{REPLACES}` goes above the first statement"
                ));
            }
            let mut names = names.split_whitespace();
            let (Some(name), None) = (names.next(), names.next()) else {
                return Err(format!("line {line}: `{REPLACES}` names no migration"));
            };
            if replaces.iter().any(|one| one == name) {
                return Err(format!("replaces `{name}` twice"));
            }
            replaces.push(name.to_owned());
        }
        let mut ways = comments
            .iter()
            .filter(|c| c.alone && (said(c) == DOWN || said(c).starts_with(NEVER)));
        let Some(way) = ways.next() else {
            return Err(format!(
                "does not say how it is undone: end it with a line `{DOWN}` and the SQL that \
                 undoes it, or with `{NEVER} <why>`"
            ));
        };
        if ways.next().is_some() {
            return Err("says twice how it is undone: one file is one change".to_owned());
        }
        let why = (said(way) != DOWN).then(|| reason(&file[way.start..]));
        if why.as_deref() == Some("") {
            return Err(format!(
                "`{NEVER}` says no reason: whoever runs `down` reads it"
            ));
        }

        let outside = comments
            .first()
            .is_some_and(|c| c.start == 0 && said(c) == OUTSIDE);
        let up = MigrationPart::read(file, 0, way.start, outside)?;
        if up.statements.is_empty() {
            return Err("holds no SQL to apply".to_owned());
        }
        let down = match why {
            Some(why) => {
                // Read from there: a statement left open above the line would span it.
                if let Some(one) = read_sql(&file[way.end..]).0.first() {
                    return Err(format!(
                        "line {}: SQL after `{NEVER}` never runs: write it above that line",
                        line_of(file, way.end + one.start)
                    ));
                }
                MigrationDown::Never { why }
            }
            None => MigrationDown::Sql(MigrationPart::read(file, way.end, file.len(), outside)?),
        };
        // Undone, the names it replaces would stay recorded, and the next `up` take them as held.
        if !replaces.is_empty() && matches!(down, MigrationDown::Sql(_)) {
            return Err(format!(
                "replaces others, and undoing it gives none of them back: end it with \
                 `{NEVER} <why>`"
            ));
        }
        Ok(Self {
            outside,
            replaces,
            up,
            down,
        })
    }

    /// Whether `text` still has a line to write: it is no migration yet.
    pub fn is_unfinished(text: &str) -> bool {
        let file = &as_written(text);
        to_write(file, &read_sql(file).1).is_some()
    }

    /// Whether `text`, a migration or not yet, says above its first statement that it stands for others.
    pub fn stands_for_others(text: &str) -> bool {
        let file = &as_written(text);
        let (statements, comments) = read_sql(file);
        let first = statements.first().map_or(file.len(), |one| one.start);
        replacing(file, &comments).any(|(c, _)| c.start < first)
    }
}

/// `text`, saved on Windows or not: the same file, its byte order mark and its line ends aside.
fn as_written(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n")
}

/// The first line of `file` left to write, and what it is to say.
fn to_write<'a>(file: &'a str, comments: &'a [SqlComment]) -> Option<(&'a SqlComment, &'a str)> {
    let mut comments = comments.iter();
    comments.find_map(|c| Some((c, c.said(file).strip_prefix(TO_WRITE)?)))
}

/// Each line `-- replaces` of `file`, and what follows it.
fn replacing<'a>(
    file: &'a str,
    comments: &'a [SqlComment],
) -> impl Iterator<Item = (&'a SqlComment, &'a str)> {
    let alone = comments.iter().filter(|c| c.alone);
    let said = alone.filter_map(|c| Some((c, c.said(file).strip_prefix(REPLACES)?)));
    said.filter(|(_, names)| names.is_empty() || names.starts_with(char::is_whitespace))
}

impl MigrationPart {
    fn read(file: &str, from: usize, to: usize, outside: bool) -> Result<Self, String> {
        let sql = &file[from..to];
        let statements = read_sql(sql).0;
        if outside && statements.len() > 1 {
            return Err(format!(
                "runs outside a transaction and holds {} statements: write one file per statement",
                statements.len()
            ));
        }
        for one in &statements {
            if let Some(why) = refused(one, outside) {
                return Err(format!("line {}: {why}", line_of(file, from + one.start)));
            }
        }
        Ok(Self {
            sql: sql.to_owned(),
            line: line_of(file, from),
            statements: statements.iter().map(|one| (one.start, one.end)).collect(),
        })
    }
}

fn line_of(file: &str, byte: usize) -> usize {
    1 + file[..byte].matches('\n').count()
}

/// What `-- cannot be undone:` says, over the comment lines right below it too.
fn reason(from: &str) -> String {
    let mut lines = from.lines();
    let first = lines.next().and_then(|line| line.strip_prefix(NEVER));
    let rest = lines.map_while(|line| line.strip_prefix("--"));
    let words: Vec<&str> = first
        .into_iter()
        .chain(rest)
        .flat_map(str::split_whitespace)
        .collect();
    words.join(" ")
}

/// Why a migration may not hold this statement.
fn refused(one: &SqlStatement, outside: bool) -> Option<String> {
    let words: Vec<&str> = one.words.iter().map(String::as_str).collect();
    let ends_the_transaction = match words[..] {
        ["begin" | "start" | "commit" | "end" | "abort", ..] | ["prepare", "transaction", ..] => {
            true
        }
        ["rollback", ref rest @ ..] => !rest.contains(&"to"),
        _ => false,
    };
    if ends_the_transaction {
        return Some(format!(
            "{} ends the transaction the migration and its record share: remove it",
            words[0].to_uppercase()
        ));
    }
    let refused = match words[..] {
        ["copy", ref rest @ ..] if rest.contains(&"stdin") || rest.contains(&"stdout") => Some(
            "COPY FROM STDIN and COPY TO STDOUT pass rows through a client, and a migration has \
             none: move them with an INSERT",
        ),
        ["create", "extension", ref rest @ ..] if !rest.starts_with(&["if", "not", "exists"]) => {
            Some("`fresh` keeps the extensions: write CREATE EXTENSION IF NOT EXISTS")
        }
        _ => None,
    };
    if let Some(why) = refused {
        return Some(why.to_owned());
    }
    let what = needs_outside(&words).filter(|_| !outside)?;
    Some(format!(
        "{what} is refused inside a transaction: make `{OUTSIDE}` the first line"
    ))
}

/// What Postgres refuses inside a transaction (`PreventInTransactionBlock`), as
/// an app's migration may write it.
fn needs_outside(words: &[&str]) -> Option<&'static str> {
    match words {
        ["create", "index", "concurrently", ..]
        | ["create", "unique", "index", "concurrently", ..] => Some("CREATE INDEX CONCURRENTLY"),
        ["drop", "index", "concurrently", ..] => Some("DROP INDEX CONCURRENTLY"),
        ["reindex", rest @ ..] if rest.contains(&"concurrently") => Some("REINDEX CONCURRENTLY"),
        ["vacuum", ..] => Some("VACUUM"),
        ["create" | "drop", "database", ..] => Some("a database's creation or removal"),
        ["alter", "system", ..] => Some("ALTER SYSTEM"),
        ["alter", "table", rest @ ..]
            if rest.contains(&"detach") && rest.contains(&"concurrently") =>
        {
            Some("DETACH PARTITION … CONCURRENTLY")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn undone_by(file: &str) -> MigrationPart {
        match MigrationFile::read(file).expect("a migration").down {
            MigrationDown::Sql(part) => part,
            MigrationDown::Never { why } => panic!("cannot be undone: {why}"),
        }
    }

    #[test]
    fn a_file_is_cut_at_its_marker_and_each_part_knows_its_line() {
        let text = "CREATE FUNCTION f() RETURNS void LANGUAGE plpgsql AS $$\nBEGIN\n-- down\nEND $$;\n\n\
                    -- down\nDROP FUNCTION f;";
        let file = MigrationFile::read(text).expect("a marker inside a body is text");
        assert_eq!((file.up.line, file.up.statements.len()), (1, 1));
        let down = undone_by(text);
        assert_eq!(down.line, 6);
        let (start, end) = down.statements[0];
        assert_eq!(&down.sql[start..end], "DROP FUNCTION f");
    }

    #[test]
    fn a_line_counts_only_where_it_stands() {
        let text =
            "SELECT 1;\n  -- down\n/*\n-- down\n*/\n-- outside a transaction\nSELECT 2;\n-- down\n";
        let file = MigrationFile::read(text).expect("the two others are comments");
        assert!(!file.outside, "not the first line");
        assert_eq!(file.up.statements.len(), 2);
        assert!(undone_by(text).statements.is_empty(), "nothing to undo");
    }

    #[test]
    fn what_is_no_migration_says_why() {
        const NO_WAY_BACK: &str = "does not say how it is undone: end it with a line `-- down` and the SQL that undoes it, or with `-- cannot be undone: <why>`";
        const COPIED: &str = "line 1: COPY FROM STDIN and COPY TO STDOUT pass rows through a client, and a migration has none: move them with an INSERT";
        const NAMES_NONE: &str = "line 2: `-- replaces` names no migration";
        const TWO_WAYS: &str = "says twice how it is undone: one file is one change";
        for (file, why) in [
            ("SELECT 1;", NO_WAY_BACK),
            ("SELECT 1;\n-- down\n-- down\n", TWO_WAYS),
            ("SELECT 1; -- one\r-- down\n-- down\n", TWO_WAYS),
            ("SELECT 1;\n-- down\n-- cannot be undone: x", TWO_WAYS),
            (
                "SELECT 1;\n-- cannot be undone:\n",
                "`-- cannot be undone:` says no reason: whoever runs `down` reads it",
            ),
            (
                "SELECT 1\n-- cannot be undone: x\n-- y\nSELECT 2;",
                "line 4: SQL after `-- cannot be undone:` never runs: write it above that line",
            ),
            (
                "SELECT 1,\n  2; -- to write: the value of org_id\n",
                "still has a line to write, line 2: the value of org_id",
            ),
            ("\n-- down\n", "holds no SQL to apply"),
            (
                "-- a\nSELECT 1; -- replaces x\n-- replaces x\n-- cannot be undone: x",
                "line 3: `-- replaces` goes above the first statement",
            ),
            (
                "-- replaces x\n-- replaces y\n-- replaces  x\nSELECT 1;\n-- cannot be undone: x",
                "replaces `x` twice",
            ),
            (
                "-- replaces x\n-- replaces \nSELECT 1;\n-- cannot be undone: x",
                NAMES_NONE,
            ),
            (
                "\n-- replaces the old one\nSELECT 1;\n-- cannot be undone: x",
                NAMES_NONE,
            ),
            (
                "-- replaces x\nSELECT 1;\n-- down\nSELECT 2;",
                "replaces others, and undoing it gives none of them back: end it with \
                 `-- cannot be undone: <why>`",
            ),
            (
                "-- outside a transaction\nSELECT 1;\nSELECT 2;\n-- down\n",
                "runs outside a transaction and holds 2 statements: write one file per statement",
            ),
            ("COPY t (a) FROM stdin;\n1\n\\.\n-- down\n", COPIED),
            ("COPY t TO STDOUT;\n-- down\n", COPIED),
            (
                "SELECT 1;\n-- down\nCREATE EXTENSION \"uuid-ossp\";",
                "line 3: `fresh` keeps the extensions: write CREATE EXTENSION IF NOT EXISTS",
            ),
        ] {
            assert_eq!(MigrationFile::read(file).unwrap_err(), why, "{file}");
        }
        MigrationFile::read("CREATE EXTENSION IF NOT EXISTS citext;\n-- down\n")
            .expect("`fresh` runs it again");
    }

    #[test]
    fn a_file_names_those_it_stands_for_above_its_first_statement() {
        let text = "-- outside a transaction\n-- why it is one\n-- replaces m2_b\r\n--replaces no\n \
                    -- replaces no\n/*\n-- replaces no\n*/\n-- replaces   a-1  \n\n\
                    SELECT '\n-- replaces no\n'; -- replaces no\n\n-- cannot be undone: it stands\n";
        let file = MigrationFile::read(text).expect("a migration");
        assert_eq!(file.replaces, ["m2_b", "a-1"]);
        let none = MigrationFile::read("-- replacesx y\nSELECT 1;\n-- down\n");
        assert_eq!(none.expect("a comment").replaces, [""; 0]);
    }

    #[test]
    fn one_not_yet_a_migration_says_what_it_is_already() {
        let head = "\u{feff}-- replaces a\r\n-- to write: it\r\nSELECT 1;\n";
        assert!(MigrationFile::is_unfinished(head) && MigrationFile::stands_for_others(head));
        // What a statement holds is its own, and below the first nothing is replaced.
        for text in [
            "SELECT 1;\n-- replaces a\n",
            "SELECT 1; -- replaces a\nSELECT '\n-- to write: it\n';",
            "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS $$\n-- replaces a\n-- to write: it\nSELECT 1 $$;",
        ] {
            assert!(!MigrationFile::stands_for_others(text), "{text}");
            assert!(!MigrationFile::is_unfinished(text), "{text}");
        }
    }

    #[test]
    fn what_ends_the_transaction_is_refused_in_either_part() {
        for (sql, word) in [
            ("BEGIN", "BEGIN"),
            ("start transaction", "START"),
            ("COMMIT", "COMMIT"),
            ("END", "END"),
            ("ABORT", "ABORT"),
            ("ROLLBACK", "ROLLBACK"),
            ("PREPARE TRANSACTION 'x'", "PREPARE"),
        ] {
            assert_eq!(
                MigrationFile::read(&format!("SELECT 1;\n-- down\n{sql};")).unwrap_err(),
                format!(
                    "line 3: {word} ends the transaction the migration and its record share: remove it"
                ),
            );
        }
        MigrationFile::read("SAVEPOINT a;\nROLLBACK TO a;\n-- down\n").expect("ends nothing");
    }

    #[test]
    fn what_postgres_runs_alone_asks_for_the_first_line() {
        for (sql, what) in [
            (
                "CREATE INDEX CONCURRENTLY i ON t (a)",
                "CREATE INDEX CONCURRENTLY",
            ),
            (
                "CREATE UNIQUE INDEX CONCURRENTLY i ON t (a)",
                "CREATE INDEX CONCURRENTLY",
            ),
            ("DROP INDEX CONCURRENTLY i", "DROP INDEX CONCURRENTLY"),
            ("REINDEX TABLE CONCURRENTLY t", "REINDEX CONCURRENTLY"),
            ("VACUUM t", "VACUUM"),
            ("CREATE DATABASE d", "a database's creation or removal"),
            ("DROP DATABASE d", "a database's creation or removal"),
            ("ALTER SYSTEM SET x = 1", "ALTER SYSTEM"),
            (
                "ALTER TABLE t DETACH PARTITION p CONCURRENTLY",
                "DETACH PARTITION … CONCURRENTLY",
            ),
        ] {
            let file = format!("{sql};\n-- down\n");
            assert_eq!(
                MigrationFile::read(&file).unwrap_err(),
                format!(
                    "line 1: {what} is refused inside a transaction: make `-- outside a transaction` the first line"
                ),
            );
            let outside = MigrationFile::read(&format!("-- outside a transaction\n{file}"));
            assert!(outside.is_ok_and(|file| file.outside), "{sql}");
        }
        MigrationFile::read("CREATE INDEX concurrently_built ON t (a);\n-- down\n")
            .expect("a name is no keyword");
    }

    #[test]
    fn a_reason_goes_on_over_the_comments_right_below() {
        let file = MigrationFile::read(
            "DROP TABLE t;\r\n\r\n-- cannot be undone: the rows\r\n-- are gone\r\n\r\n-- and more\r\n",
        )
        .expect("a migration");
        assert!(
            matches!(&file.down, MigrationDown::Never { why } if why == "the rows are gone"),
            "{:?}",
            file.down
        );
        assert_eq!(file.up.sql, "DROP TABLE t;\n\n");
    }

    #[test]
    fn a_file_saved_on_windows_is_the_same_file() {
        let text = "-- outside a transaction\nCREATE INDEX CONCURRENTLY i ON t (a);\n\n-- down\nDROP INDEX CONCURRENTLY i;\n";
        let saved = format!("\u{feff}{}", text.replace('\n', "\r\n"));
        let read = |text: &str| format!("{:?}", MigrationFile::read(text).expect("a migration"));
        assert_eq!(read(&saved), read(text));
    }
}
