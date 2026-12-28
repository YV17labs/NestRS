//! `singular` names the operations `ops` leaves out here: nothing reads it, so it
//! is refused, never dropped without a word.

use nest_rs::graphql::{crud, resolver};

#[resolver]
struct CountriesResolver;

#[crud(service = CountriesService, ops = [list], singular = "country")]
impl CountriesResolver {}

fn main() {}
