//! A root field is an operation with a posture of its own, so none is derived off
//! another's answer.

use nest_rs::graphql::{operations, resolver};

#[resolver]
struct CountResolver;

#[operations]
impl CountResolver {
    #[query]
    #[public]
    #[graphql(derived(name = "total", into = "i64"))]
    async fn count(&self) -> i32 {
        1
    }
}

fn main() {}
