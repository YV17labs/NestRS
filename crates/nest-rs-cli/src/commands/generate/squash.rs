//! `nestrs g migration <name> --squash`: one file of SQL in place of every migration listed, or of
//! those SeaORM applied where none is. The app's own `draft` binary dumps the database they make,
//! and what `pg_dump` wrote is cut into a migration here.

use nest_rs_codegen::__private::{MigrationFile, SqlStatement, read_sql};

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
    let folder = asked(ws, name, &["--squash"])?;
    let read = |file: &str| {
        let path = folder.path().join(file);
        std::fs::read_to_string(&path).map_err(CliError::file(FileAction::Read, &path))
    };
    let (dump, names) = (read("dump.sql")?, read("replaces.txt")?);
    let sql = cut(&dump, &names.lines().collect::<Vec<_>>()).map_err(CliError::NoSquash)?;

    let mut s = Scaffold::new();
    let file = |name: &str| ws.migrations_sql().join(format!("{name}.sql"));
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
    println!("Read it, then: nestrs run db up");
    Ok(())
}

/// What `pg_dump` says, as one migration that stands for `names`; or why it is none.
///
/// Cut statement by statement: a row may hold a line that reads as any other of the dump.
fn cut(dump: &str, names: &[&str]) -> Result<String, String> {
    let mut sql: String = names
        .iter()
        .map(|name| format!("-- replaces {name}\n"))
        .collect();
    for one in read_sql(dump).0.iter().filter(|one| is_kept(one)) {
        let text = &dump[one.start..one.end];
        let text = match text.contains('\r') && one.words.starts_with(&["insert".to_owned()]) {
            true => spelled(text),
            false => text.to_owned(),
        };
        sql += &format!("\n{text};\n");
    }
    let several = if names.len() == 1 { "" } else { "s" };
    sql += &format!(
        "\n-- cannot be undone: it stands for {} migration{several}\n",
        names.len()
    );
    MigrationFile::read(&sql)?;
    Ok(sql)
}

/// Whether a migration keeps this statement of a dump: neither the settings of its session, nor
/// what `psql` alone reads, nor what the owner of an extension alone may say of it.
fn is_kept(one: &SqlStatement) -> bool {
    let words: Vec<&str> = one.words.iter().map(String::as_str).collect();
    match words[..] {
        // A function's body is read before the table it names.
        ["set", "check_function_bodies", ..] => true,
        // `\restrict` ends with no semicolon: the first setting is of its statement.
        ["set" | "restrict", ..]
        | ["select", "pg_catalog", "set_config", ..]
        | ["comment", "on", "extension", ..] => false,
        _ => true,
    }
}

/// `insert` with each of its texts as `E'…'`, a carriage return spelled in it: a migration's file
/// is read with the line ends of Windows made ours, and a row would lose its own.
fn spelled(insert: &str) -> String {
    let mut sql = String::new();
    let mut open = None;
    let mut chars = insert.chars().peekable();
    while let Some(c) = chars.next() {
        match (open, c) {
            // Bits, `B'01'`, hold neither.
            (None, '\'') if !sql.ends_with('B') => sql.push('E'),
            (Some('\''), '\\') => sql.push('\\'),
            (Some('\''), '\r') => {
                sql.push_str("\\r");
                continue;
            }
            _ => {}
        }
        sql.push(c);
        match open {
            None if matches!(c, '\'' | '"') => open = Some(c),
            // Doubled, it is one of the text.
            Some(quote) if c == quote => match chars.next_if_eq(&c) {
                Some(again) => sql.push(again),
                None => open = None,
            },
            _ => {}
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
        let sql = cut(&dump, &["1_a", "2_b"]).expect("a migration");
        assert_eq!(
            sql,
            format!(
                "-- replaces 1_a\n-- replaces 2_b\n\n{}\n\n\
                 -- cannot be undone: it stands for 2 migrations\n",
                kept.join("\n\n")
            )
        );
        let one = cut(&dump, &["1_a"]).expect("a migration");
        assert!(one.ends_with(" 1 migration\n"), "{one}");
        assert_eq!(
            cut(&dump, &["1_a", "a name"]).unwrap_err(),
            "line 2: `-- replaces` names no migration"
        );
    }

    #[test]
    fn a_carriage_return_of_a_row_is_spelled() {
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
        let kept = "INSERT INTO a VALUES ('\\');\nINSERT INTO a VALUES ('\r\n');\nCREATE FUNCTION f() AS 'a\r\n\\';";
        let sql = cut(kept, &["1_a"]).expect("a migration");
        assert!(sql.contains("VALUES ('\\');"), "{sql}");
        assert!(sql.contains("VALUES (E'\\r\n');"), "{sql}");
        assert!(sql.contains("AS 'a\r\n\\';"), "{sql}");
    }
}
