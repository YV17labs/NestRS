//! A `#[pipe]` that would run nothing, or that nothing here reads, is refused where it is written.

use nest_rs::core::input;
use nest_rs::pipes::Trim;

#[input]
pub struct SignUpDto {
    #[pipe()]
    pub email: String,
    #[pipe("trim")]
    pub nickname: String,
    #[pipe(Trim)]
    #[pipe(Trim)]
    pub handle: String,
    #[pipe(Trim)]
    #[serde(skip)]
    pub country: String,
}

#[input]
#[serde(from = "String")]
pub struct TagDto {
    #[pipe(Trim)]
    pub name: String,
}

fn main() {}
