//! rust-embed registers the files it read and never the folder, so a page that
//! joins `docs/` would not rebuild the CLI without this line.

fn main() {
    println!("cargo:rerun-if-changed=docs");
}
