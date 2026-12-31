//! `migrations![…]`: the list, each file read and refused as it compiles.

use std::collections::HashMap;
use std::path::Path;

use nest_rs_codegen::__private::{MigrationDown, MigrationFile, MigrationPart};
use nest_rs_codegen::Refusals;
use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{LitStr, Token};

/// The list `input` names, each file read in `folder`. One with a line left to write is refused, but
/// where `variable` is set: it `lists_unfinished` then.
pub(crate) fn migrations(
    input: TokenStream,
    folder: &Path,
    variable: &str,
    lists_unfinished: bool,
) -> TokenStream {
    read(input, folder, variable, lists_unfinished).unwrap_or_else(|refused| {
        let refused = refused.to_compile_error();
        // The call site keeps its type, so nothing but the refusals is said.
        quote! { { #refused &[] } }
    })
}

fn read(
    input: TokenStream,
    folder: &Path,
    variable: &str,
    lists_unfinished: bool,
) -> syn::Result<TokenStream> {
    let listed = Punctuated::<LitStr, Token![,]>::parse_terminated.parse2(input)?;
    let mut refusals = Refusals::default();
    let (mut files, mut migrations) = (Vec::new(), Vec::new());
    let names: Vec<String> = listed.iter().map(LitStr::value).collect();
    let mut replaced: HashMap<String, String> = HashMap::new();
    let mut before = String::new();
    for literal in &listed {
        let name = literal.value();
        let mut refuse = |why: String| {
            refusals.push(syn::Error::new(
                literal.span(),
                format!("migration `{name}` {why}"),
            ));
        };
        if name <= before {
            refuse(format!(
                "is listed after `{before}`: the list is in the order of the dates"
            ));
        }
        // It names a file and a record, and is written in SQL to run by hand.
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        let path = folder.join(format!("{name}.sql"));
        let read = if name.chars().all(plain) {
            std::fs::read_to_string(&path)
                .map_err(|error| format!("is not read from `sql/{name}.sql`: {error}"))
                .and_then(|text| match MigrationFile::is_unfinished(&text) {
                    true if lists_unfinished => Ok(None),
                    _ => MigrationFile::read(&text).map(Some),
                })
        } else {
            Err("is no name for a migration: letters, digits, `_` and `-` alone".to_owned())
        };
        match read {
            Ok(file) => {
                for one in file.iter().flat_map(|file| &file.replaces) {
                    if names.contains(one) {
                        refuse(format!(
                            "replaces `{one}`, which is listed: take it off the list"
                        ));
                    } else if let Some(by) = replaced.insert(one.clone(), name.clone()) {
                        refuse(format!("replaces `{one}`, which `{by}` replaces already"));
                    }
                }
                files.push(path.to_string_lossy().into_owned());
                migrations
                    .push(file.map_or_else(|| unfinished(&name), |file| migration(&name, &file)));
            }
            Err(why) => refuse(why),
        }
        before = name;
    }
    refusals.finish()?;
    if migrations.is_empty() {
        return Ok(quote! { &[] });
    }
    Ok(quote! {
        {
            // Rebuilds the crate when a file changes.
            const _: &[&[u8]] = &[#(::core::include_bytes!(#files)),*];
            // And when it is compiled under the variable, or no more.
            const _: ::core::option::Option<&str> = ::core::option_env!(#variable);
            &[#(#migrations),*]
        }
    })
}

/// One that only `status` speaks of.
fn unfinished(name: &str) -> TokenStream {
    quote! { ::nest_rs_orm::__private::Migration::unfinished(#name) }
}

fn migration(name: &str, file: &MigrationFile) -> TokenStream {
    let outside = file.outside;
    let replaces = &file.replaces;
    let up = part(&file.up);
    let down = match &file.down {
        MigrationDown::Sql(down) => {
            let down = part(down);
            quote! { Sql(#down) }
        }
        MigrationDown::Never { why } => quote! { Never { why: #why } },
    };
    quote! {
        ::nest_rs_orm::__private::Migration {
            name: #name,
            unfinished: false,
            outside: #outside,
            replaces: &[#(#replaces),*],
            up: #up,
            down: ::nest_rs_orm::__private::Down::#down,
        }
    }
}

fn part(part: &MigrationPart) -> TokenStream {
    let MigrationPart {
        sql,
        line,
        statements,
    } = part;
    let statements = statements
        .iter()
        .map(|(start, end)| quote! { (#start, #end) });
    quote! {
        ::nest_rs_orm::__private::Part {
            sql: #sql,
            line: #line,
            statements: &[#(#statements),*],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crate's `sql/`, holding `names`, each a migration.
    fn folder(names: &[&str]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("a folder");
        for name in names {
            write(&folder, name, "SELECT 1;\n-- down\n");
        }
        folder
    }

    fn write(folder: &tempfile::TempDir, name: &str, text: &str) {
        std::fs::write(folder.path().join(format!("{name}.sql")), text).expect("a file");
    }

    /// Each refusal of `list`, with the text it is reported at.
    fn refused(list: &str, folder: &tempfile::TempDir) -> Vec<(String, String)> {
        read(
            list.parse().expect("tokens"),
            folder.path(),
            "LISTED",
            false,
        )
        .expect_err("a refused list")
        .into_iter()
        .map(|one| {
            let at = one.span().source_text().expect("a place in the list");
            (at, one.to_string())
        })
        .collect()
    }

    #[test]
    fn every_refusal_of_a_list_comes_each_at_its_own_name() {
        let folder = folder(&["b"]);
        write(&folder, "a", "SELECT 1;");
        assert_eq!(
            refused(r#""a", "a'b", "b", "c""#, &folder),
            [
                (
                    r#""a""#.to_owned(),
                    "migration `a` does not say how it is undone: end it with a line `-- down` and the SQL that undoes it, or with `-- cannot be undone: <why>`".to_owned(),
                ),
                (
                    r#""a'b""#.to_owned(),
                    "migration `a'b` is no name for a migration: letters, digits, `_` and `-` alone".to_owned(),
                ),
                (
                    r#""c""#.to_owned(),
                    "migration `c` is not read from `sql/c.sql`: No such file or directory (os error 2)".to_owned(),
                ),
            ]
        );
    }

    #[test]
    fn a_name_replaced_leaves_the_list_and_is_replaced_once() {
        let folder = folder(&["a", "d"]);
        let standing = |names: &[&str]| {
            let names: String = names.iter().map(|n| format!("-- replaces {n}\n")).collect();
            format!("{names}SELECT 1;\n-- cannot be undone: it stands for others\n")
        };
        write(&folder, "b", &standing(&["a", "x", "b"]));
        write(&folder, "c", &standing(&["x", "y", "d"]));
        let told =
            |name: &str, why: &str| (format!("{name:?}"), format!("migration `{name}` {why}"));
        assert_eq!(
            refused(r#""a", "b", "c", "d""#, &folder),
            [
                told("b", "replaces `a`, which is listed: take it off the list"),
                told("b", "replaces `b`, which is listed: take it off the list"),
                told("c", "replaces `x`, which `b` replaces already"),
                told("c", "replaces `d`, which is listed: take it off the list"),
            ]
        );
        write(&folder, "c", &standing(&["y"]));
        let expanded = read(
            r#""c""#.parse().expect("tokens"),
            folder.path(),
            "LISTED",
            false,
        );
        let expanded = expanded.expect("a list").to_string();
        assert!(expanded.contains(r#"replaces : & ["y"] ,"#), "{expanded}");
    }

    #[test]
    fn a_list_out_of_the_order_of_its_dates_is_refused_a_name_twice_included() {
        let folder = folder(&["a", "b"]);
        for (list, name, before) in [(r#""b", "a""#, "a", "b"), (r#""a", "b", "b""#, "b", "b")] {
            assert_eq!(
                refused(list, &folder),
                [(
                    format!("{name:?}"),
                    format!(
                        "migration `{name}` is listed after `{before}`: the list is in the order of the dates"
                    )
                )]
            );
        }
    }

    #[test]
    fn a_refused_list_expands_to_its_refusals_and_an_empty_list() {
        let expanded = migrations(quote! { "a" }, folder(&[]).path(), "LISTED", false);
        let block: syn::Block = syn::parse2(expanded).expect("a block");
        assert_eq!(block.stmts.len(), 2);
        let last = block.stmts.last();
        assert_eq!(quote! { #last }.to_string(), quote! { &[] }.to_string());
    }

    #[test]
    fn a_line_left_to_write_is_listed_where_the_variable_is_set_and_refused_elsewhere() {
        let folder = folder(&["b"]);
        write(&folder, "a", "-- to write: it\n\n-- down\n");
        assert_eq!(
            refused(r#""a", "b""#, &folder),
            [(
                r#""a""#.to_owned(),
                "migration `a` still has a line to write, line 1: it".to_owned()
            )]
        );
        let expanded = migrations(quote! { "a", "b" }, folder.path(), "LISTED", true).to_string();
        assert!(expanded.contains(r#"unfinished ("a")"#), "{expanded}");
        assert!(expanded.contains(r#"name : "b""#), "{expanded}");
        // Cargo builds it again once the variable is gone.
        assert!(
            expanded.contains(r#"option_env ! ("LISTED")"#),
            "{expanded}"
        );
        // It stands for a file with a line to write, and for no other that is no migration.
        write(&folder, "a", "SELECT 1;");
        let other = migrations(quote! { "a", "b" }, folder.path(), "LISTED", true).to_string();
        assert!(other.contains("does not say how it is undone"), "{other}");
    }

    #[test]
    fn the_crate_is_rebuilt_when_any_file_changes() {
        let folder = folder(&["a", "b"]);
        let expanded = migrations(quote! { "a", "b", }, folder.path(), "LISTED", false).to_string();
        assert_eq!(expanded.matches("include_bytes !").count(), 2, "{expanded}");
        for name in ["a.sql", "b.sql"] {
            let path = folder.path().join(name);
            assert!(expanded.contains(&format!("{path:?}")), "{expanded}");
        }
        assert_eq!(
            migrations(TokenStream::new(), folder.path(), "LISTED", false).to_string(),
            "& []"
        );
    }
}
