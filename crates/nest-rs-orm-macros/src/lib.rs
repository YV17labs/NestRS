//! The macros of `nest-rs-orm`, which re-exports them.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use std::path::Path;

use proc_macro::TokenStream;

mod migrations;

/// `migrations!["20260101_000000_create_post", …]` — the list of an app's
/// migrations, each read from the crate's `sql/<name>.sql` and compiled into the
/// binary: nothing is read nor parsed when it runs. `nest_rs_orm::__private::migrate` runs
/// it, and shows a whole binary.
///
/// A file is SQL cut by a line of its own, which says how it is undone:
///
/// ```sql
/// CREATE TABLE post (id bigint PRIMARY KEY, title text NOT NULL);
///
/// -- down
/// DROP TABLE post;
/// ```
///
/// - `-- down`: what stands below undoes what stands above. Nothing below means there is
///   nothing to undo.
/// - `-- cannot be undone: <why>`, in its place: `down` refuses it, and says why.
/// - `-- outside a transaction`, as the first line: neither part runs in a transaction, as
///   `CREATE INDEX CONCURRENTLY` asks, and each is one statement at most.
///
/// # Expands to
///
/// A constant `&'static [Migration]`. A name of anything but ASCII letters, digits, `_`
/// and `-`, a file that is no migration, one that is not there and a list out of the order
/// of its dates are compile errors, each at the name it is about, all of a list's at once.
#[proc_macro]
pub fn migrations(input: TokenStream) -> TokenStream {
    #[expect(
        clippy::disallowed_methods,
        reason = "cargo's own variable, naming the crate being compiled"
    )]
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    ::nest_rs_codegen::reroot(migrations::migrations(
        input.into(),
        &Path::new(&folder).join("sql"),
    ))
    .into()
}
