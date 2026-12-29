//! A key is written in the call, where it is checked as it compiles.

use nest_rs::i18n::t;

fn said(key: &str) -> String {
    t!(key, id = 42)
}

fn main() {
    said("orders.confirmed");
}
