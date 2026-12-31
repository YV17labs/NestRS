//! What may be said of a statement the server refused: where its file holds it and why,
//! never a value of a row nor the file's text.

use nest_rs_core::error_message;
use nest_rs_database::__private::target::ORM;
use sqlx::postgres::{PgDatabaseError, PgErrorPosition, PgSeverity};

use super::migration::{Migration, Part};
use super::sqlstate;
use crate::ended::Ended;

impl Ended {
    /// `migration` failed as `met` in `part`, `at` the statement that was running, where one
    /// was.
    pub(crate) fn failed_at(
        migration: &Migration,
        part: &Part,
        at: Option<usize>,
        met: &sqlx::Error,
    ) -> Self {
        let name = migration.name;
        let ended = Self::failed("migration failed").with("migration", name);
        // What the run asks between two statements points nowhere in the file.
        let refused = at.and(server(met));
        let position = match refused.and_then(PgDatabaseError::position) {
            // Counted in characters, from 1, over what was sent.
            Some(PgErrorPosition::Original(place)) => {
                let found = part.sql.char_indices().nth(place.saturating_sub(1));
                let end = part.statements.last().map(|(_, end)| *end);
                // The end of the input is the last statement's: the one it cut short.
                found.map(|(byte, _)| byte).or(end)
            }
            _ => None,
        };
        let line = match position {
            // A mistake of grammar is met before the first statement runs.
            Some(byte) => Some(part.line_of(byte)),
            None => at
                .and_then(|nth| part.statements.get(nth))
                .map(|&(start, end)| {
                    let context = refused.and_then(PgDatabaseError::r#where);
                    let inner =
                        context.and_then(|context| line_in_block(&part.sql[start..end], context));
                    part.line_of(start) + inner.unwrap_or(0)
                }),
        };
        let line = line.map(|line| format!(":{line}")).unwrap_or_default();
        ended
            .with("at", format!("sql/{name}.sql{line}"))
            .refused_at(position.map(|byte| part.sql.split_at(byte)), met)
    }

    /// `fresh` failed as `met`. Its block names objects of the catalog alone, so what
    /// Postgres says of it is said, but where a function it set off, an event trigger's, ran
    /// too: that one may quote a row.
    pub(crate) fn failed_to_wipe(met: &sqlx::Error) -> Self {
        // Two lines: the DROP, and the block it is in.
        let alone = |context: &str| context.lines().count() == 2;
        let refused = server(met).filter(|refused| refused.r#where().is_some_and(alone));
        Self::failed("migration run failed")
            .with_some("error", refused.map(PgDatabaseError::message))
            .with_some("hint", refused.and_then(PgDatabaseError::hint))
            .because_of(met)
    }

    /// This end, with what was `met`.
    pub(crate) fn because_of(self, met: &sqlx::Error) -> Self {
        self.refused_at(None, met)
    }

    /// This end, with what was `met`, the file cut `at` what it points at.
    fn refused_at(self, at: Option<(&str, &str)>, met: &sqlx::Error) -> Self {
        let Some(refused) = server(met) else {
            return self.with("error", said(met));
        };
        let code = refused.code();
        let mut ended = self.with("code", named(code));
        let repeats = |(before, from)| quotes(from, code) || names_a_password(before);
        if speaks_of_the_file(refused) && !at.is_some_and(repeats) {
            ended = ended.with("error", refused.message());
            // `DROP … CASCADE` is no advice to give here.
            let hint = refused.hint().filter(|_| code != "2BP01");
            // The view, the key: names of the schema alone, for these three.
            let detail = refused
                .detail()
                .filter(|_| matches!(code, "0A000" | "2BP01" | "42804"));
            let detail = detail.map(|detail| detail.lines().collect::<Vec<_>>().join("; "));
            ended = ended.with_some("hint", hint).with_some("because", detail);
        }
        let remedy = match code {
            "55P03" => {
                Some("another session holds this table: see pg_stat_activity, then run it again")
            }
            "42501" => Some("migrate runs as the role that owns the schema"),
            _ => None,
        };
        ended
            .with_some("table", refused.table())
            .with_some("column", refused.column())
            .with_some("constraint", refused.constraint())
            .with_some("type", refused.data_type())
            .with_some("remedy", remedy)
    }
}

/// Postgres's own sentence may quote a row (`invalid input syntax for type integer:
/// "bob"`). It cannot when it points into the file, said while reading it, nor for these
/// codes, which name objects of the schema. A statement run by another has a context, and
/// may have been built from a row.
fn speaks_of_the_file(refused: &PgDatabaseError) -> bool {
    refused.r#where().is_none()
        && (matches!(refused.position(), Some(PgErrorPosition::Original(_)))
            || matches!(
                refused.code(),
                "0A000"
                    | "25001"
                    | "2BP01"
                    | "42501"
                    | "42701"
                    | "42710"
                    | "42723"
                    | "42804"
                    | "42809"
                    | "42P06"
                    | "42P07"
                    | "42P16"
                    | "42P17"
                    | "55006"
            ))
}

/// Whether the sentence that refuses `from` by `code` holds a text the file quotes, which may
/// be a password: Postgres repeats what it points at, a function's body included, and all
/// that follows a quote or a comment never closed.
fn quotes(from: &str, code: &str) -> bool {
    // `E'…'`, `U&'…'`.
    let prefix = |c: char| c.is_ascii_alphabetic() || c == '&';
    match from.trim_start_matches(prefix).chars().next() {
        Some('\'' | '$') => true,
        // A name, said unless it is what breaks the grammar: one never closed.
        Some('"') => code == "42601",
        _ => from.starts_with("/*"),
    }
}

/// Whether what follows `before` stands where a password does: one the file forgot to quote.
fn names_a_password(before: &str) -> bool {
    let mut words = before
        .trim_end()
        .rsplit(|c: char| !c.is_alphanumeric() && c != '_');
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("password"))
}

/// How far below its first line a `DO` block failed, which Postgres counts from its `$$`:
/// `PL/pgSQL function inline_code_block line 5 at SQL statement`.
fn line_in_block(statement: &str, context: &str) -> Option<usize> {
    let (_, after) = context.rsplit_once("inline_code_block line ")?;
    let (line, _) = after.split_once(' ')?;
    let (before, _) = statement.split_once('$')?;
    (before.matches('\n').count() + line.parse::<usize>().ok()?).checked_sub(1)
}

/// What `met` says, no value in it nor a line of the server's own source.
pub(crate) fn said(met: &sqlx::Error) -> String {
    match (server(met), met) {
        (Some(refused), _) => named(refused.code()),
        (None, sqlx::Error::Io(why)) => {
            format!("the database gave no answer: {}", error_message(why))
        }
        // Its text may quote what was read.
        _ => "the database gave no answer: what came does not follow its protocol".to_owned(),
    }
}

/// `code`, and Postgres's name for it.
fn named(code: &str) -> String {
    let named = format!("{code} {}", sqlstate::name(code));
    named.trim_end().to_owned()
}

/// What the server itself refused.
pub(crate) fn server(met: &sqlx::Error) -> Option<&PgDatabaseError> {
    met.as_database_error()?.try_downcast_ref()
}

/// Each code Postgres has for what does not exist.
const ABSENT: [&str; 6] = ["42704", "42P01", "42703", "42883", "3F000", "3D000"];

/// Whether what `met` was to undo is not there.
pub(crate) fn absent(met: &sqlx::Error) -> bool {
    server(met).is_some_and(|met| ABSENT.contains(&met.code()))
}

/// Say that `at`, a statement of `part`, which undoes `migration`, is passed over, in the
/// words its failure would have: what it names is not there.
pub(crate) fn passed_over(
    migration: &Migration,
    part: &Part,
    at: Option<usize>,
    met: &sqlx::Error,
) {
    let said = Ended::failed_at(migration, part, at, met);
    tracing::warn!(
        target: ORM,
        migration = migration.name,
        at = said.field("at"),
        code = said.field("code"),
        error = said.field("error"),
        "a statement names what is not there: passed over",
    );
}

/// Whether `met` left no session to go on with.
pub(crate) fn lost(met: &sqlx::Error) -> bool {
    server(met)
        .is_none_or(|server| matches!(server.severity(), PgSeverity::Fatal | PgSeverity::Panic))
}
