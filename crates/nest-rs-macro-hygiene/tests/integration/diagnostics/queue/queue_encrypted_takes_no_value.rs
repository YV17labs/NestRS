//! A flag declares by its presence: given a value or a list, it is refused where
//! it is written.

use nest_rs::queue::queue;

#[queue(name = "exports", job = String, encrypted = true)]
struct ExportsQueue;

#[queue(encrypted("aes"), name = "reports", job = String)]
struct ReportsQueue;

fn main() {}
