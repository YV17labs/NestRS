//! [`Cast`] — what a change of its type does to the values a column holds.

use nest_rs_database::__private::{ColumnSize, SqlType};

/// A type, in the word the boot has for it, and how much a column of it holds at most.
pub(super) type Typed<'a> = (&'a str, Option<ColumnSize>);

/// How the values of a type come through another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Cast {
    /// Each as it was.
    Keeps,
    /// Each as it was, but two that were equal may no longer be: why.
    Loosens(&'static str),
    /// Each as it was, or the statement fails and changes nothing.
    Fails,
    /// Some otherwise, and nothing says which: why.
    Loses(&'static str),
}

/// A type, by what its values do in a change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind<'a> {
    /// A text, and what is said of two it finds equal that no other does.
    Text(Option<&'static str>),
    /// The app's own type of labels.
    Labels,
    Integer(usize),
    Other(&'a str),
}

const INTEGERS: [&str; 3] = ["smallint", "integer", "bigint"];

impl<'a> Kind<'a> {
    fn of(word: &'a str) -> Self {
        if word.contains(" under the nondeterministic collation ") {
            return Self::Text(Some("two its collation found equal no longer are"));
        }
        if let Some(size) = INTEGERS.iter().position(|integer| *integer == word) {
            return Self::Integer(size);
        }
        match word {
            "text" | "varchar" | "name" => Self::Text(None),
            "character" => Self::Text(Some("a space at its end was ignored, and no longer is")),
            _ if word.starts_with('"') => Self::Labels,
            _ if word.rsplit('.').next() == Some("citext") => {
                Self::Text(Some("`Ann` and `ann` were equal, and no longer are"))
            }
            _ => Self::Other(word),
        }
    }

    fn is_text(self) -> bool {
        matches!(self, Self::Text(_))
    }
}

/// The items of the list `word` says, or `word` itself.
fn item(word: &str) -> (&str, bool) {
    word.strip_suffix("[]")
        .map_or((word, false), |item| (item, true))
}

impl Cast {
    /// From one type to another.
    pub(super) fn between(from: Typed<'_>, to: Typed<'_>) -> Self {
        let held = match Kind::of(from.0) {
            Kind::Integer(size) => Some(ColumnSize::Digits {
                precision: [5, 10, 19][size],
                scale: 0,
            }),
            _ => from.1,
        };
        match (Self::of_words(from.0, to.0), to.1) {
            (Self::Keeps, Some(to)) if to.rounds(held) => {
                Self::Loses("its last places are rounded")
            }
            (Self::Keeps, Some(to)) if !to.holds(held) => Self::Fails,
            (does, _) => does,
        }
    }

    /// From one to another, whatever the size of each.
    fn of_words(from: &str, to: &str) -> Self {
        let ((from, list), (to, lists)) = (item(from), item(to));
        if list != lists {
            return Self::Loses("a value may change");
        }
        if from == to && !from.starts_with('"') {
            return Self::Keeps;
        }
        match (Kind::of(from), Kind::of(to)) {
            (Kind::Text(Some(why)), Kind::Text(None)) => Self::Loosens(why),
            (from, Kind::Text(_)) if from.is_text() => Self::Keeps,
            (from, Kind::Labels) if from.is_text() => Self::Fails,
            (Kind::Labels, Kind::Labels) => Self::Fails,
            (Kind::Labels | Kind::Integer(_), Kind::Text(_)) => Self::Keeps,
            (Kind::Other("numeric" | "boolean" | "uuid"), Kind::Text(_)) => Self::Keeps,
            (from, Kind::Integer(_)) if from.is_text() => Self::Loses("007 becomes 7"),
            (from, Kind::Other("uuid")) if from.is_text() => Self::Fails,
            (from, Kind::Other("date" | "time" | "timestamp" | "timestamptz"))
                if from.is_text() =>
            {
                Self::Loses("a part of the text may be ignored")
            }
            (Kind::Integer(from), Kind::Integer(to)) if from < to => Self::Keeps,
            (Kind::Integer(_), Kind::Integer(_)) => Self::Fails,
            (Kind::Integer(_), Kind::Other("numeric"))
            | (Kind::Integer(0 | 1), Kind::Other("double precision"))
            | (Kind::Integer(0), Kind::Other("real"))
            | (Kind::Other("real"), Kind::Other("double precision")) => Self::Keeps,
            (Kind::Integer(_), Kind::Other("real" | "double precision")) => {
                Self::Loses("a large number loses its last digits")
            }
            (Kind::Other("numeric" | "real" | "double precision"), Kind::Integer(_)) => {
                Self::Loses("a fraction is rounded")
            }
            (Kind::Other("double precision"), Kind::Other("real"))
            | (Kind::Other("numeric"), Kind::Other("real" | "double precision")) => {
                Self::Loses("digits are lost")
            }
            (Kind::Other("real" | "double precision"), Kind::Other("numeric")) => {
                Self::Loses("the last digits are rounded")
            }
            (Kind::Other("date"), Kind::Other("timestamp")) => Self::Fails,
            (Kind::Other("timestamptz"), Kind::Other("timestamp"))
            | (Kind::Other("timestamp" | "date"), Kind::Other("timestamptz")) => {
                Self::Loses("the time zone is the session's")
            }
            (Kind::Other("timestamp" | "timestamptz"), Kind::Other("date")) => {
                Self::Loses("the time of day is dropped")
            }
            (Kind::Other("timestamp" | "timestamptz"), Kind::Other("time")) => {
                Self::Loses("the day is dropped")
            }
            _ => Self::Loses("a value may change"),
        }
    }

    /// Whether the table is written again for it: a text takes another as it is, and so does a number
    /// one of as many places, where it holds all the other does.
    pub(super) fn rewrites(from: Typed<'_>, to: Typed<'_>) -> bool {
        let scale = |size| match size {
            Some(ColumnSize::Digits { scale, .. }) => Some(scale),
            _ => None,
        };
        let padded = |word| ["character", "name"].contains(&word);
        let as_it_is = match (Kind::of(from.0), Kind::of(to.0)) {
            (Kind::Text(_), Kind::Text(_)) => !padded(from.0) && !padded(to.0),
            (Kind::Other("numeric"), Kind::Other("numeric")) => {
                to.1.is_none() || scale(to.1) == scale(from.1)
            }
            _ => false,
        };
        !as_it_is || to.1.is_some_and(|to| !to.holds(from.1))
    }

    /// Whether the statement may be refused for a value.
    pub(super) fn may_fail(self, from: Typed<'_>, to: Typed<'_>) -> bool {
        match self {
            Self::Fails => true,
            Self::Loosens(_) => to.1.is_some_and(|to| !to.holds(from.1)),
            Self::Keeps | Self::Loses(_) => false,
        }
    }

    /// Whether it cuts, in silence, the spaces a text ends with past the length it is given.
    pub(super) fn cuts(from: Typed<'_>, to: Typed<'_>) -> bool {
        let shorter = |to: &ColumnSize| matches!(to, ColumnSize::Length(_)) && !to.holds(from.1);
        Kind::of(from.0).is_text() && to.1.as_ref().is_some_and(shorter)
    }

    /// The end of the statement that casts `column` to `written`, the statement's word for `to`,
    /// where Postgres does not cast it by itself.
    pub(super) fn using(column: &str, from: &str, to: &str, written: &str) -> String {
        let ((of, list), (item, _)) = (item(from), item(to));
        let text = if list { "::text[]" } else { "::text" };
        match (Kind::of(of), Kind::of(item)) {
            (_, Kind::Text(_)) => String::new(),
            (Kind::Labels, Kind::Labels) => format!(" USING {column}{text}::{written}"),
            (from, _) if from.is_text() => format!(" USING {column}::{written}"),
            _ => String::new(),
        }
    }

    /// Whether a default of one of these types is written again for the other: a text or a label
    /// keeps the word for its type.
    pub(super) fn renews_a_default(from: &str, to: &str) -> bool {
        let worded = |word| {
            let kind = Kind::of(item(word).0);
            kind.is_text() || kind == Kind::Labels
        };
        worded(from) || worded(to)
    }

    /// The end of a statement that casts `column` to `written` for the developer to correct.
    pub(super) fn to_correct(column: &str, from: &str, to: SqlType, written: &str) -> String {
        let zoned = [from, &to.to_string()].contains(&"timestamptz");
        match to {
            SqlType::Timestamp | SqlType::LocalDateTime if zoned => {
                format!(" USING {column} AT TIME ZONE 'UTC'")
            }
            // A cast to a length would cut in silence.
            SqlType::Text => format!(" USING {column}::text"),
            _ => format!(" USING {column}::{written}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_kept_or_refused_or_the_change_says_what_it_does_to_it() {
        let state = "\"order_state\"";
        let cases = [
            ("integer", "bigint", Cast::Keeps),
            ("integer[]", "bigint[]", Cast::Keeps),
            ("bigint", "smallint", Cast::Fails),
            ("bigint", "numeric", Cast::Keeps),
            ("integer", "double precision", Cast::Keeps),
            ("smallint", "real", Cast::Keeps),
            ("real", "double precision", Cast::Keeps),
            ("uuid", "text", Cast::Keeps),
            ("boolean", "text", Cast::Keeps),
            (state, "text", Cast::Keeps),
            ("varchar", "text", Cast::Keeps),
            (
                "public.citext",
                "text",
                Cast::Loosens("`Ann` and `ann` were equal, and no longer are"),
            ),
            (
                "character",
                "text",
                Cast::Loosens("a space at its end was ignored, and no longer is"),
            ),
            (
                "text under the nondeterministic collation folding",
                "text",
                Cast::Loosens("two its collation found equal no longer are"),
            ),
            ("text", "public.citext", Cast::Keeps),
            ("text", "uuid", Cast::Fails),
            ("text", state, Cast::Fails),
            (state, "\"other_state\"", Cast::Fails),
            ("date", "timestamp", Cast::Fails),
            ("text", "integer", Cast::Loses("007 becomes 7")),
            ("numeric", "integer", Cast::Loses("a fraction is rounded")),
            (
                "bigint",
                "double precision",
                Cast::Loses("a large number loses its last digits"),
            ),
            (
                "date",
                "timestamptz",
                Cast::Loses("the time zone is the session's"),
            ),
            (
                "timestamptz",
                "date",
                Cast::Loses("the time of day is dropped"),
            ),
            ("timestamp", "time", Cast::Loses("the day is dropped")),
            (
                "text",
                "date",
                Cast::Loses("a part of the text may be ignored"),
            ),
            ("text", "text[]", Cast::Loses("a value may change")),
            ("text", "jsonb", Cast::Loses("a value may change")),
            (
                "app.each_mood",
                "\"app\".\"mood\"",
                Cast::Loses("a value may change"),
            ),
        ];
        for (from, to, does) in cases {
            assert_eq!(
                Cast::between((from, None), (to, None)),
                does,
                "{from} to {to}"
            );
        }
    }

    const fn length(most: u32) -> Option<ColumnSize> {
        Some(ColumnSize::Length(most))
    }

    const fn digits(precision: u32, scale: i32) -> Option<ColumnSize> {
        Some(ColumnSize::Digits { precision, scale })
    }

    #[test]
    fn a_size_that_holds_the_other_keeps_each_value_and_one_that_rounds_is_said() {
        let rounded = Cast::Loses("its last places are rounded");
        let folded = "`Ann` and `ann` were equal, and no longer are";
        for (from, to, does) in [
            (("varchar", length(8)), ("text", length(16)), Cast::Keeps),
            (("varchar", length(8)), ("text", length(8)), Cast::Keeps),
            (("varchar", length(8)), ("text", None), Cast::Keeps),
            (("varchar", length(8)), ("text", length(4)), Cast::Fails),
            (("text", None), ("text", length(4)), Cast::Fails),
            (("text", None), ("varchar", None), Cast::Keeps),
            (("uuid", None), ("varchar", length(40)), Cast::Fails),
            (("\"state\"", None), ("varchar", length(40)), Cast::Fails),
            (("citext", None), ("text", length(4)), Cast::Loosens(folded)),
            (
                ("numeric", digits(10, 2)),
                ("numeric", digits(12, 4)),
                Cast::Keeps,
            ),
            (("numeric", digits(10, 2)), ("numeric", None), Cast::Keeps),
            (
                ("numeric", digits(10, 2)),
                ("numeric", digits(9, 2)),
                Cast::Fails,
            ),
            (
                ("numeric", digits(10, 2)),
                ("numeric", digits(10, 3)),
                Cast::Fails,
            ),
            (
                ("numeric", digits(10, 2)),
                ("numeric", digits(20, 1)),
                rounded,
            ),
            (("numeric", None), ("numeric", digits(10, 2)), rounded),
            (("smallint", None), ("numeric", digits(7, 2)), Cast::Keeps),
            (("smallint", None), ("numeric", digits(6, 2)), Cast::Fails),
            (("integer", None), ("numeric", digits(12, 2)), Cast::Keeps),
            (("integer", None), ("numeric", digits(11, 2)), Cast::Fails),
            (("bigint", None), ("numeric", digits(21, 2)), Cast::Keeps),
            (("bigint", None), ("numeric", digits(20, 2)), Cast::Fails),
            (("integer", None), ("numeric", digits(20, -2)), rounded),
        ] {
            assert_eq!(Cast::between(from, to), does, "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_text_that_loosens_may_be_refused_too_and_the_spaces_past_its_length_are_cut() {
        let folded = ("public.citext", None);
        for (from, to, fails, cuts) in [
            (folded, ("text", None), false, false),
            (folded, ("text", length(4)), true, true),
            (("varchar", length(8)), ("text", length(9)), false, false),
            (("varchar", length(8)), ("text", length(4)), true, true),
            (("\"state\"", None), ("varchar", length(4)), true, false),
            (
                ("numeric", digits(9, 2)),
                ("numeric", digits(8, 2)),
                true,
                false,
            ),
        ] {
            let does = Cast::between(from, to);
            assert_eq!(does.may_fail(from, to), fails, "{from:?} to {to:?}");
            assert_eq!(Cast::cuts(from, to), cuts, "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_table_is_written_again_but_for_what_takes_another_as_it_is() {
        for (from, to, rewrites) in [
            (("varchar", None), ("text", None), false),
            (("text", None), ("varchar", None), false),
            (("public.citext", None), ("text", None), false),
            (("text", None), ("text", length(8)), true),
            (("varchar", length(8)), ("text", length(16)), false),
            (("varchar", length(8)), ("text", None), false),
            (("varchar", length(16)), ("text", length(8)), true),
            (("character", None), ("text", None), true),
            (("name", None), ("text", None), true),
            (("text", None), ("character", None), true),
            (("varchar[]", None), ("text[]", None), true),
            (("integer", None), ("text", None), true),
            (
                ("numeric", digits(10, 2)),
                ("numeric", digits(12, 2)),
                false,
            ),
            (("numeric", digits(10, 2)), ("numeric", None), false),
            (("numeric", digits(10, 2)), ("numeric", digits(12, 4)), true),
            (("numeric", digits(12, 2)), ("numeric", digits(10, 2)), true),
            (("numeric", None), ("numeric", digits(10, 2)), true),
            (("integer", None), ("numeric", digits(10, 2)), true),
        ] {
            assert_eq!(Cast::rewrites(from, to), rewrites, "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_text_left_to_write_is_never_cast_to_its_length() {
        let how = Cast::to_correct("doc", "jsonb", SqlType::Text, "varchar(4)");
        assert_eq!(how, " USING doc::text");
    }

    #[test]
    fn a_change_postgres_does_not_do_by_itself_says_how() {
        let using = |from, to, written| Cast::using("state", from, to, written);
        let of_state = "\"order_state\"";
        assert_eq!(using("integer", "bigint", "bigint"), "");
        assert_eq!(using(of_state, "text", "text"), "");
        assert_eq!(using("text", "uuid", "uuid"), " USING state::uuid");
        assert_eq!(
            using("\"paid\"", of_state, "order_state"),
            " USING state::text::order_state"
        );
        assert_eq!(
            using("\"paid\"[]", "\"order_state\"[]", "order_state[]"),
            " USING state::text[]::order_state[]"
        );
    }
}
