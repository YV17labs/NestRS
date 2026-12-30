//! A crate saying nothing yet is told which file to write.

use nest_rs::i18n::t;

fn main() {
    println!("{}", t!("orders.greeting"));
}
