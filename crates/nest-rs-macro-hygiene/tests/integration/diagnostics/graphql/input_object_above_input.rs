//! A derive above `#[input]` reads the fields before it: GraphQL would run none of their pipes.

use nest_rs::core::input;
use nest_rs::graphql::async_graphql::{InputObject, InputType};
use nest_rs::pipes::Trim;
use nest_rs::pipes::validator::Validate;

#[derive(InputObject)]
#[input]
pub struct SignUpInput {
    #[pipe(Trim)]
    pub email: String,
}

#[derive(InputObject)]
#[input]
#[graphql(concrete(name = "SignUpsInput", params(SignUpInput)))]
pub struct PageInput<T: InputType + Validate> {
    #[pipe(Trim)]
    pub title: String,
    pub items: Vec<T>,
}

fn main() {}
