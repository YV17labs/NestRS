//! rust-embed registers the files it read and never the folder, so a page that
//! joins `docs/` or a table that joins `docs-redirects/` would not rebuild the
//! CLI without these lines.

fn main() {
    println!("cargo:rerun-if-changed=docs");
    println!("cargo:rerun-if-changed=docs-redirects");
}
