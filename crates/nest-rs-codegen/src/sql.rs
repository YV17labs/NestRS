//! Where each statement of a text ends, by the rules `psql` follows
//! (`psqlscan.l`): quotes, dollar quotes, nested comments, parentheses, and the
//! `BEGIN ATOMIC … END` body of a function, whose semicolons end nothing.

/// One statement, as the server counts it.
#[derive(Clone, Debug)]
pub struct SqlStatement {
    /// The byte its first word begins on.
    pub start: usize,
    /// The byte after its last word, the semicolon left out.
    pub end: usize,
    /// Its bare words, lower case, outside quotes and parentheses.
    pub words: Vec<String>,
}

/// A `--` comment outside every quote.
#[derive(Clone, Debug)]
pub struct SqlComment {
    /// The byte its first dash is on.
    pub start: usize,
    /// The byte its line ends on.
    pub end: usize,
    /// Alone on its line, from the first column.
    pub alone: bool,
}

impl SqlComment {
    /// Its text in `sql`, its dashes first.
    pub(crate) fn said<'a>(&self, sql: &'a str) -> &'a str {
        sql[self.start..self.end].trim_end()
    }
}

/// The statements of `sql` and its `--` comments, each in order.
pub fn read_sql(sql: &str) -> (Vec<SqlStatement>, Vec<SqlComment>) {
    let b = sql.as_bytes();
    let (mut statements, mut comments) = (Vec::new(), Vec::new());
    let mut open: Option<SqlStatement> = None;
    let (mut i, mut last, mut parens, mut body) = (0, 0, 0usize, 0usize);
    // The last word is an `E'…'`: one more text on a line below goes on with it, escapes too.
    let mut escaped = false;

    while i < b.len() {
        let start = i;
        match b[i] {
            c if c.is_ascii_whitespace() || c == 0x0b => {
                i += 1;
                continue;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && !ends_a_line(b[i]) {
                    i += 1;
                }
                comments.push(SqlComment {
                    start,
                    end: i,
                    alone: start == 0 || ends_a_line(b[start - 1]),
                });
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = block_comment(b, i);
                escaped = false;
                continue;
            }
            b';' if parens == 0 && body == 0 => {
                if let Some(mut one) = open.take() {
                    one.end = last;
                    statements.push(one);
                }
                i += 1;
                escaped = false;
                continue;
            }
            _ => {}
        }

        let one = open.get_or_insert(SqlStatement {
            start,
            end: start,
            words: Vec::new(),
        });
        let goes_on = std::mem::take(&mut escaped);
        match b[i] {
            b'"' => i = quoted(b, i, b'"', false),
            b'\'' => {
                escaped = goes_on && b[last..start].iter().any(|c| ends_a_line(*c));
                i = quoted(b, i, b'\'', escaped);
            }
            b'$' => i = dollar_quoted(b, i).unwrap_or(i + 1),
            b'(' => {
                parens += 1;
                i += 1;
            }
            b')' => {
                parens = parens.saturating_sub(1);
                i += 1;
            }
            c if is_word(c) => {
                while i < b.len() && (is_word(b[i]) || b[i] == b'$') {
                    i += 1;
                }
                let word = sql[start..i].to_lowercase();
                if word == "e" && b.get(i) == Some(&b'\'') {
                    i = quoted(b, i, b'\'', true);
                    escaped = true;
                } else if parens == 0 {
                    match word.as_str() {
                        "begin" if creates_a_routine(&one.words) => body += 1,
                        "case" if body > 0 => body += 1,
                        "end" => body = body.saturating_sub(1),
                        _ => {}
                    }
                    one.words.push(word);
                }
            }
            _ => i += 1,
        }
        last = i;
    }
    if let Some(mut one) = open {
        one.end = last;
        statements.push(one);
    }
    (statements, comments)
}

/// `sql`, of no comment, in pieces that make it whole again: each word, each text and each name in
/// its quotes, and each other character.
pub fn sql_pieces(sql: &str) -> Vec<&str> {
    let b = sql.as_bytes();
    let mut pieces = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        i = match b[i] {
            b'"' => quoted(b, i, b'"', false),
            b'\'' => quoted(b, i, b'\'', matches!(pieces.last(), Some(&("e" | "E")))),
            b'$' => dollar_quoted(b, i).unwrap_or(i + 1),
            c if is_word(c) => {
                let word = b[i..].iter().take_while(|c| is_word(**c) || **c == b'$');
                i + word.count()
            }
            _ => i + 1,
        };
        pieces.push(&sql[start..i]);
    }
    pieces
}

/// A lone carriage return does, for Postgres.
fn ends_a_line(c: u8) -> bool {
    matches!(c, b'\n' | b'\r')
}

fn is_word(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphanumeric() || c >= 0x80
}

/// `CREATE [OR REPLACE] {FUNCTION | PROCEDURE}`: the only statement whose
/// `BEGIN` opens a body.
fn creates_a_routine(words: &[String]) -> bool {
    let words: Vec<&str> = words.iter().take(4).map(String::as_str).collect();
    matches!(
        words[..],
        ["create", "function" | "procedure", ..]
            | ["create", "or", "replace", "function" | "procedure"]
    )
}

/// The byte after the block comment opened at `i`, which may hold others.
fn block_comment(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0;
    while i < b.len() {
        if b[i..].starts_with(b"/*") {
            depth += 1;
            i += 2;
        } else if b[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                break;
            }
        } else {
            i += 1;
        }
    }
    i
}

/// The byte after a quoted text: a doubled quote stays inside, and a backslash
/// escapes only in `E'…'`.
fn quoted(b: &[u8], mut i: usize, quote: u8, escapes: bool) -> usize {
    i += 1;
    while i < b.len() {
        if escapes && b[i] == b'\\' {
            i += 2;
        } else if b[i] == quote {
            if b.get(i + 1) != Some(&quote) {
                return i + 1;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    b.len()
}

/// The byte after `$tag$ … $tag$`, or `None` where the `$` opens none (`$1`).
fn dollar_quoted(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < b.len() && is_word(b[i]) && !(i == start + 1 && b[i].is_ascii_digit()) {
        i += 1;
    }
    if b.get(i) != Some(&b'$') {
        return None;
    }
    let tag = &b[start..=i];
    let from = i + 1;
    let closed = b[from..].windows(tag.len()).position(|w| w == tag);
    Some(closed.map_or(b.len(), |at| from + at + tag.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pieces_of_a_statement_make_it_whole_again() {
        for (sql, pieces) in [
            ("a$1 = 'it''s'", &["a$1", " ", "=", " ", "'it''s'"][..]),
            (
                r"E'\'(' '\'(1)",
                &["E", r"'\'('", " ", r"'\'", "(", "1", ")"],
            ),
            (
                "\"a\"\"(\".é,$x$ $$ $x$",
                &["\"a\"\"(\"", ".", "é", ",", "$x$ $$ $x$"],
            ),
            ("$1;'open", &["$", "1", ";", "'open"]),
        ] {
            assert_eq!(sql_pieces(sql), pieces);
            assert_eq!(pieces.concat(), sql);
        }
    }

    #[test]
    fn a_semicolon_ends_a_statement_only_where_postgres_says() {
        for (sql, count) in [
            ("", 0),
            ("-- only a comment ;", 0),
            (";;", 0),
            ("SELECT 1", 1),
            ("SELECT 1;; SELECT 2;", 2),
            ("SELECT ';', \"a;b\", 'it''s;'; SELECT 2", 2),
            (r"SELECT E'\';', '\'; SELECT 2", 2),
            ("SELECT E'a'\n'\\';' -- it's\n\n '\\';'; SELECT 2", 2),
            ("SELECT E'a',\n'\\'; SELECT 2", 2),
            ("SELECT E'a' '\\'; SELECT 2", 2),
            ("SELECT E'a' /* a */\n'\\'; SELECT 2", 2),
            ("SELECT E'a';\n'\\'; SELECT 2", 3),
            ("SELECT $$ ; $a$ ; $$, $a$ ; $$ ; $a$; SELECT 2", 2),
            ("SELECT a$1;SELECT 2", 2),
            ("/* ; /* ; */ ; */ SELECT 1; -- ;\n SELECT 2", 2),
            (
                "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2)); SELECT 1",
                2,
            ),
            (
                "DO $$ BEGIN IF 1 = 1 THEN PERFORM 1; END IF; END $$; SELECT 1",
                2,
            ),
            (
                "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 1 END; END; SELECT 1",
                2,
            ),
            (
                "CREATE OR REPLACE PROCEDURE p() BEGIN ATOMIC SELECT 1; END; SELECT 1",
                2,
            ),
        ] {
            assert_eq!(read_sql(sql).0.len(), count, "{sql}");
        }
    }
}
