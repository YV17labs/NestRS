//! `nestrs g migration <name> --squash`: one file of SQL in place of every migration listed, or of
//! those SeaORM applied where none is. The app's own `draft` binary dumps the database they make,
//! and what `pg_dump` wrote is cut into a migration here.

use std::path::PathBuf;

use nest_rs_codegen::__private::{MigrationFile, read_sql, sql_pieces};

use super::draft::{asked, dated, written};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult, FileAction};
use crate::migration_list::{MigrationList, replace_migrations};
use crate::scaffold::Scaffold;

pub(super) fn squash(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    dry_run: bool,
) -> CliResult<()> {
    let file = |name: &str| ws.migrations_sql().join(format!("{name}.sql"));
    let read = |path: PathBuf| {
        std::fs::read_to_string(&path).map_err(CliError::file(FileAction::Read, &path))
    };
    // The list, and each file that leaves with it.
    let sources = || -> CliResult<Vec<String>> {
        let files = list.names.iter().map(|name| file(name));
        [ws.migrations_lib()]
            .into_iter()
            .chain(files)
            .map(read)
            .collect()
    };
    let before = sources()?;
    let folder = asked(ws, name, &["--squash"])?;
    if sources()? != before {
        return Err(CliError::MigrationsEdited);
    }
    let of = |name: &str| read(folder.path().join(name));
    let (dump, names, role) = (of("dump.sql")?, of("replaces.txt")?, of("role.txt")?);
    let names: Vec<&str> = names.lines().collect();
    let Cut { sql, left_out } = cut(&dump, &names, &role).map_err(CliError::NoSquash)?;

    let mut s = Scaffold::new();
    let files = dated(list, vec![(name.to_owned(), sql)]);
    for (name, sql) in &files {
        s.create(file(name), sql.clone());
        s.edit(ws.migrations_lib(), replace_migrations(name.clone()));
    }
    for listed in &list.names {
        s.remove(file(listed));
    }
    let what = match list.names.len() {
        0 => "1 file".to_owned(),
        replaced => format!("1 file, in place of {replaced}"),
    };
    written(ws, s, &what, &files, dry_run)?;
    if !left_out.is_empty() {
        println!("Left out, since each may hold a secret; give them to each database by hand:");
        left_out.iter().for_each(|one| println!("  {one}"));
    }
    println!("Read it, then: nestrs run db up");
    Ok(())
}

/// A dump cut to a migration.
#[derive(Debug)]
struct Cut {
    sql: String,
    /// Each statement left out, or its options: one line, and no value of it.
    left_out: Vec<String>,
}

/// What `pg_dump`, signed in as `role`, says, as one migration that stands for `names`; or why it is
/// none.
///
/// Cut statement by statement: a row may hold a line that reads as any other of the dump.
fn cut(dump: &str, names: &[&str], role: &str) -> Result<Cut, String> {
    let mut sql: String = names
        .iter()
        .map(|name| format!("-- replaces {name}\n"))
        .collect();
    let mut left_out = Vec::new();
    for one in &read_sql(dump).0 {
        let words: Vec<&str> = one.words.iter().map(String::as_str).collect();
        if is_of_its_session(&words) {
            continue;
        }
        let whole = nested(&dump[one.start..one.end]);
        let kept = without_secrets(&words, &whole);
        if kept.len() < whole.len() && (words[0] == "create" || words.contains(&"options")) {
            left_out.push(outline(&whole));
        }
        let Some(mut text) = without_role(&words, kept, role) else {
            continue;
        };
        if text.contains('\r') {
            text = spelled(&text);
        }
        if text.contains('\r') {
            return Err("names something with a carriage return in it".to_owned());
        }
        sql += &format!("\n{text};\n");
    }
    let several = if names.len() == 1 { "" } else { "s" };
    sql += &format!(
        "\nRESET search_path;\n\n-- cannot be undone: it stands for {} migration{several}\n",
        names.len()
    );
    MigrationFile::read(&sql)?;
    Ok(Cut { sql, left_out })
}

/// Whether a statement is of the dump's own session, and no migration's: a setting, what `psql` alone
/// reads, or what the owner of an extension alone may say of it.
fn is_of_its_session(words: &[&str]) -> bool {
    match words {
        // A function's body is read before the table it names, and a table is kept as its app says.
        [
            "set",
            "check_function_bodies" | "default_table_access_method",
            ..,
        ] => false,
        // `\restrict` ends with no semicolon: the first setting is of its statement.
        ["set" | "reset" | "restrict", ..] | ["comment", "on", "extension", ..] => true,
        _ => false,
    }
}

/// A piece of a statement, and how many parentheses hold it, its own left out.
type Piece<'a> = (&'a str, usize);

fn nested(statement: &str) -> Vec<Piece<'_>> {
    let mut depth = 0usize;
    let pieces = sql_pieces(statement).into_iter();
    pieces
        .map(|piece| {
            depth = depth.saturating_sub((piece == ")").into());
            let held = depth;
            depth += usize::from(piece == "(");
            (piece, held)
        })
        .collect()
}

/// What a file may hold of a statement. How to sign in elsewhere is none of it, nor what a wrapper
/// takes in `OPTIONS (…)`: nothing says which of them is a secret.
fn without_secrets<'a, 'b>(words: &[&str], whole: &'b [Piece<'a>]) -> &'b [Piece<'a>] {
    match words {
        [_, "subscription", ..]
        | [_, "on", "subscription", ..]
        | ["create", "user", "mapping", ..] => &[],
        ["create", "server" | "foreign", ..] | ["alter", "foreign", ..] => {
            match whole.iter().position(|(piece, _)| *piece == "OPTIONS") {
                None => whole,
                // It says the options of a column, and nothing else.
                Some(_) if words[0] == "alter" => &[],
                Some(at) => {
                    let mut said = whole[..at].iter();
                    let last = said.rposition(|(piece, _)| !piece.trim().is_empty());
                    &whole[..last.map_or(0, |last| last + 1)]
                }
            }
        }
        _ => whole,
    }
}

/// A statement on one line, what its texts and its parentheses hold left out.
fn outline(whole: &[Piece<'_>]) -> String {
    let told = whole
        .iter()
        .filter(|(piece, held)| *held == 0 && *piece != ")");
    let told = told.map(|(piece, _)| match *piece {
        "(" => "(…)",
        text if text.starts_with('\'') => "'…'",
        other => other,
    });
    let told: String = told.collect();
    told.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A statement where `role`, which dumped, is the one that migrates; none where it says alone that
/// what the file makes is that one's. No file makes the schema `public`.
fn without_role(words: &[&str], pieces: &[Piece<'_>], role: &str) -> Option<String> {
    if pieces.is_empty() {
        return None;
    }
    let names_roles = matches!(
        words,
        ["alter" | "grant" | "revoke", ..] | ["create", "policy", ..]
    );
    let quoted = format!("\"{}\"", role.replace('"', "\"\""));
    let mut text = String::new();
    let mut last = "";
    for (piece, held) in pieces {
        let is_role = names_roles
            && *held == 0
            && (*piece == role || *piece == quoted)
            && matches!(last, "TO" | "FROM" | "ROLE" | ",");
        text += if is_role { "CURRENT_USER" } else { piece };
        if !piece.trim().is_empty() {
            last = piece;
        }
    }
    let is_its_own = text.ends_with(" OWNER TO CURRENT_USER") && words[1] != "schema";
    (!is_its_own).then_some(text)
}

/// `statement` with each of its texts as `E'…'`, a carriage return spelled in it: a migration's file
/// is read with the line ends of Windows made ours, and a text would lose its own.
fn spelled(statement: &str) -> String {
    let told = |text: &str| text.replace('\r', r"\r");
    let escaped = |text: &str| told(&text.replace('\\', r"\\"));
    let mut sql = String::new();
    for piece in sql_pieces(statement) {
        match piece.as_bytes() {
            [b'\'', ..] if sql.ends_with('E') => sql += &told(piece),
            // Bits, `B'01'`, hold none.
            [b'\'', ..] if !sql.ends_with('B') => sql += &format!("E{}", escaped(piece)),
            [b'$', _, ..] => {
                let tag = piece[1..].find('$').map_or(0, |at| at + 2);
                let body = &piece[tag..piece.len() - tag];
                sql += &format!("E'{}'", escaped(&body.replace('\'', "''")));
            }
            _ => sql += piece,
        }
    }
    sql
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_is_cut_by_statement_and_a_row_keeps_every_line() {
        let row =
            "INSERT INTO public.note VALUES (1, 'a\nSET x = 1;\n\\restrict nestrs\n-- down\n');";
        let kept = [
            "SET check_function_bodies = false;",
            "SET default_table_access_method = heap;",
            "CREATE EXTENSION IF NOT EXISTS citext WITH SCHEMA public;",
            "CREATE TABLE public.note (\n    id integer,\n    text text\n);",
            row,
            "SELECT pg_catalog.setval('public.note_id_seq', 1, true);",
            "COMMENT ON TABLE public.note IS 'what is said';",
        ];
        let dump = format!(
            "--\n-- PostgreSQL database dump\n--\n\n\\restrict nestrs\n\nSET statement_timeout = 0;\nSET row_security = off;\n\
             SELECT pg_catalog.set_config('search_path', '', false);\n{}\n\n\
             COMMENT ON EXTENSION citext IS 'x';\n--\n-- complete\n--\n\n",
            kept.join("\n\n-- Name: x; Type: TABLE\n\n"),
        );
        let Cut { sql, left_out } = cut(&dump, &["1_a", "2_b"], "me").expect("a migration");
        assert_eq!(left_out, [""; 0]);
        // Written where each name says its schema, and where the server finds no other first.
        assert_eq!(
            sql,
            format!(
                "-- replaces 1_a\n-- replaces 2_b\n\n\
                 SELECT pg_catalog.set_config('search_path', '', false);\n\n{}\n\n\
                 RESET search_path;\n\n\
                 -- cannot be undone: it stands for 2 migrations\n",
                kept.join("\n\n")
            )
        );
        let one = cut(&dump, &["1_a"], "me").expect("a migration").sql;
        assert!(one.ends_with(" 1 migration\n"), "{one}");
        assert_eq!(
            cut(&dump, &["1_a", "a name"], "me").unwrap_err(),
            "line 2: `-- replaces` names no migration"
        );
    }

    /// The one statement of `dump` as its migration keeps it, none where it does not, and what the
    /// command says is left out.
    fn alone(dump: &str, role: &str) -> (Option<String>, Vec<String>) {
        let Cut { sql, left_out } = cut(dump, &["1_a"], role).expect("a migration");
        let (_, kept) = sql.split_once("-- replaces 1_a\n\n").expect(&sql);
        let end = kept.find("RESET search_path;\n\n-- cannot be undone");
        let kept = kept[..end.expect(&sql)].trim_end();
        ((!kept.is_empty()).then(|| kept.to_owned()), left_out)
    }

    #[test]
    fn the_role_that_dumped_is_the_one_that_migrates() {
        let kept = [
            // Another's own is another's here too: what runs as its owner keeps its rights.
            "ALTER FUNCTION public.f() OWNER TO limited;",
            "GRANT SELECT ON TABLE public.me TO reader WITH GRANT OPTION;",
            "CREATE POLICY p ON public.a TO reader USING ((owner = 'x TO me'::text));",
            "ALTER TABLE public.a OWNER TO \"me too\";",
            "CREATE VIEW public.a AS\n SELECT id,\n    me\n   FROM public.b;",
        ];
        for statement in kept {
            assert_eq!(alone(statement, "me"), (Some(statement.into()), vec![]));
        }
        for (role, statement, sql) in [
            ("me", "ALTER TABLE public.a OWNER TO me;", None),
            (
                "Me \"too",
                "ALTER TABLE public.a OWNER TO \"Me \"\"too\";",
                None,
            ),
            (
                "me",
                "ALTER SCHEMA public OWNER TO me;",
                Some("ALTER SCHEMA public OWNER TO CURRENT_USER;"),
            ),
            (
                "me",
                "ALTER DEFAULT PRIVILEGES FOR ROLE me IN SCHEMA me GRANT SELECT ON TABLES TO reader;",
                Some(
                    "ALTER DEFAULT PRIVILEGES FOR ROLE CURRENT_USER IN SCHEMA me GRANT SELECT ON TABLES TO reader;",
                ),
            ),
            (
                "me",
                "REVOKE ALL ON TABLE public.me FROM me;",
                Some("REVOKE ALL ON TABLE public.me FROM CURRENT_USER;"),
            ),
            (
                "Me",
                "GRANT SELECT(id),UPDATE(\"Me\") ON TABLE \"Me\".me TO \"Me\" WITH GRANT OPTION;",
                Some(
                    "GRANT SELECT(id),UPDATE(\"Me\") ON TABLE \"Me\".me TO CURRENT_USER WITH GRANT OPTION;",
                ),
            ),
            (
                "me",
                "CREATE POLICY \"a TO me\" ON public.me FOR SELECT TO reader, me USING ((id IS DISTINCT FROM me));",
                Some(
                    "CREATE POLICY \"a TO me\" ON public.me FOR SELECT TO reader, CURRENT_USER USING ((id IS DISTINCT FROM me));",
                ),
            ),
            // Whose right it was to give is not written, nor is the end of it.
            (
                "me",
                "SET SESSION AUTHORIZATION reader;\nRESET SESSION AUTHORIZATION;",
                None,
            ),
        ] {
            let sql = sql.map(str::to_owned);
            assert_eq!(alone(statement, role), (sql, vec![]), "{statement}");
        }
    }

    #[test]
    fn what_may_hold_a_secret_is_named_and_not_written() {
        for (statement, sql, said) in [
            (
                "CREATE FOREIGN DATA WRAPPER w OPTIONS (\n    key 'hunter2'\n);",
                Some("CREATE FOREIGN DATA WRAPPER w;"),
                "CREATE FOREIGN DATA WRAPPER w OPTIONS (…)",
            ),
            (
                "CREATE SERVER \"a OPTIONS (\n b\" FOREIGN DATA WRAPPER w OPTIONS (\n    key 'hunter2',\n    b 'OPTIONS (\n'\n);",
                Some("CREATE SERVER \"a OPTIONS (\n b\" FOREIGN DATA WRAPPER w;"),
                "CREATE SERVER \"a OPTIONS ( b\" FOREIGN DATA WRAPPER w OPTIONS (…)",
            ),
            (
                "CREATE FOREIGN TABLE public.far (\n    options integer\n)\nSERVER s\nOPTIONS (\n    url 'hunter2'\n);",
                Some("CREATE FOREIGN TABLE public.far (\n    options integer\n)\nSERVER s;"),
                "CREATE FOREIGN TABLE public.far (…) SERVER s OPTIONS (…)",
            ),
            (
                "ALTER FOREIGN TABLE ONLY public.far ALTER COLUMN n OPTIONS (\n    url 'hunter2'\n);",
                None,
                "ALTER FOREIGN TABLE ONLY public.far ALTER COLUMN n OPTIONS (…)",
            ),
            (
                "CREATE USER MAPPING FOR me SERVER s OPTIONS (\n    password 'hunter2'\n);",
                None,
                "CREATE USER MAPPING FOR me SERVER s OPTIONS (…)",
            ),
            // It could not read them.
            (
                "CREATE USER MAPPING FOR PUBLIC SERVER s;",
                None,
                "CREATE USER MAPPING FOR PUBLIC SERVER s",
            ),
            (
                "CREATE SUBSCRIPTION sub CONNECTION 'password=hunter2' PUBLICATION p WITH (connect = false);",
                None,
                "CREATE SUBSCRIPTION sub CONNECTION '…' PUBLICATION p WITH (…)",
            ),
        ] {
            let sql = sql.map(str::to_owned);
            assert_eq!(
                alone(statement, "me"),
                (sql, vec![said.to_owned()]),
                "{statement}"
            );
        }
        for of_it in [
            "ALTER SUBSCRIPTION sub OWNER TO other;",
            "COMMENT ON SUBSCRIPTION sub IS 'a';",
        ] {
            assert_eq!(alone(of_it, "me"), (None, vec![]), "{of_it}");
        }
        for kept in [
            "CREATE SERVER s FOREIGN DATA WRAPPER w;",
            "CREATE VIEW public.a AS\n SELECT options\n   FROM public.b;",
        ] {
            assert_eq!(alone(kept, "me"), (Some(kept.into()), vec![]));
        }
    }

    #[test]
    fn a_carriage_return_is_spelled_wherever_a_text_holds_it() {
        for (insert, sql) in [
            (
                "INSERT INTO \"it's\\\" VALUES ('a\r\nb', 'it''s \\ ''', B'01', NULL, '')",
                "INSERT INTO \"it's\\\" VALUES (E'a\\r\nb', E'it''s \\\\ ''', B'01', NULL, E'')",
            ),
            (
                "INSERT INTO \"a\"\"'\" VALUES ('\r')",
                "INSERT INTO \"a\"\"'\" VALUES (E'\\r')",
            ),
        ] {
            assert_eq!(spelled(insert), sql);
        }
        for (dump, sql) in [
            (
                "INSERT INTO a VALUES ('\\');",
                "INSERT INTO a VALUES ('\\');",
            ),
            (
                "INSERT INTO a VALUES ('\r\n');",
                "INSERT INTO a VALUES (E'\\r\n');",
            ),
            (
                "COMMENT ON TABLE a IS 'a\r\nb';",
                "COMMENT ON TABLE a IS E'a\\r\nb';",
            ),
            (
                "CREATE TYPE s AS ENUM (\n    'a\rb',\n    'c'\n);",
                "CREATE TYPE s AS ENUM (\n    E'a\\rb',\n    E'c'\n);",
            ),
            (
                "ALTER TABLE a ADD CHECK ((b <> E'\\\\\r'::text));",
                "ALTER TABLE a ADD CHECK ((b <> E'\\\\\\r'::text));",
            ),
            (
                "CREATE FUNCTION f(int) AS $_$\r\n SELECT $1 || '\\' $_$;",
                "CREATE FUNCTION f(int) AS E'\\r\n SELECT $1 || ''\\\\'' ';",
            ),
        ] {
            assert_eq!(alone(dump, "me").0.as_deref(), Some(sql));
        }
        let refused = cut("CREATE TABLE \"a\rb\" ();", &["1_a"], "me").unwrap_err();
        assert_eq!(refused, "names something with a carriage return in it");
    }
}
