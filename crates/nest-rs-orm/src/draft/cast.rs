//! [`Cast`] — what a change of its type does to the values a column holds.

use nest_rs_database::__private::SqlType;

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
    /// A text of so many letters at most.
    Bounded,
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
            "text" | "name" => Self::Text(None),
            "character" => Self::Text(Some("a space at its end was ignored, and no longer is")),
            "varchar" => Self::Bounded,
            _ if word.starts_with('"') => Self::Labels,
            _ if word.rsplit('.').next() == Some("citext") => {
                Self::Text(Some("`Ann` and `ann` were equal, and no longer are"))
            }
            _ => Self::Other(word),
        }
    }

    fn is_text(self) -> bool {
        matches!(self, Self::Text(_) | Self::Bounded)
    }
}

/// The items of the list `word` says, or `word` itself.
fn item(word: &str) -> (&str, bool) {
    word.strip_suffix("[]")
        .map_or((word, false), |item| (item, true))
}

impl Cast {
    /// From one type to another, each in the word the boot has for it.
    pub(super) fn between(from: &str, to: &str) -> Self {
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
            (from, Kind::Bounded) if from.is_text() => Self::Fails,
            (from, Kind::Labels) if from.is_text() => Self::Fails,
            (Kind::Labels, Kind::Labels) => Self::Fails,
            (Kind::Labels | Kind::Integer(_), Kind::Bounded) => Self::Fails,
            (Kind::Labels | Kind::Integer(_), Kind::Text(_)) => Self::Keeps,
            (Kind::Other("numeric" | "boolean" | "uuid"), Kind::Bounded) => Self::Fails,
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

    /// Whether the table is written again for it: a text of no length takes another as it is. `to`
    /// is its type whole.
    pub(super) fn rewrites(from: &str, to: &str) -> bool {
        let taken = Kind::of(from).is_text() && from != "character";
        !(taken && ["text", "character varying"].contains(&to))
    }

    /// The end of the statement that casts `column` to `written`, the statement's word for `to`,
    /// where Postgres does not cast it by itself.
    pub(super) fn using(column: &str, from: &str, to: &str, written: &str) -> String {
        let ((of, list), (item, _)) = (item(from), item(to));
        let text = if list { "::text[]" } else { "::text" };
        match (Kind::of(of), Kind::of(item)) {
            (_, Kind::Text(_) | Kind::Bounded) => String::new(),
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
            (state, "varchar", Cast::Fails),
            ("integer", "varchar", Cast::Fails),
            ("uuid", "varchar", Cast::Fails),
            ("text", "public.citext", Cast::Keeps),
            ("text", "varchar", Cast::Fails),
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
            assert_eq!(Cast::between(from, to), does, "{from} to {to}");
        }
    }

    #[test]
    fn a_table_is_written_again_but_for_a_text_that_takes_another_as_it_is() {
        for (from, to, rewrites) in [
            ("varchar", "text", false),
            ("text", "character varying", false),
            ("text", "character varying(8)", true),
            ("character", "text", true),
            ("varchar[]", "text[]", true),
            ("integer", "text", true),
        ] {
            assert_eq!(Cast::rewrites(from, to), rewrites, "{from} to {to}");
        }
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
