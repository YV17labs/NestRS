//! A noun `#[crud]` is given that names the list and the get alike: `NewsResolver`
//! already lists `news`. Refused at the noun, since one schema serves one
//! operation under a name.

use nest_rs::graphql::{crud, resolver};

#[resolver]
struct NewsResolver;

#[crud(service = NewsService, singular = "news")]
impl NewsResolver {}

fn main() {}
