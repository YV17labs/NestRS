//! An expression says the type it answers, and its text is held to what a condition's is.

use nest_rs_orm_macros::expression;

fn main() {
    let _ = expression!("(2)" as i32);
    let _ = expression!("random()");
    let _ = expression!("random()" as);
    let _ = expression!("(SELECT 1)" as i64);
}
