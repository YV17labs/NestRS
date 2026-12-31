//! A field whose type names a parameter that nothing says is `Validate` does not compile: its rules
//! would be passed over in silence.

use nest_rs::core::input;

#[input]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
}

fn main() {}
