//! An argument holding a value whose type declares rules, where nothing would run them: refused on
//! every edge by the one check, shown here on a body.

use nest_rs::core::input;
use nest_rs::http::{Json, controller, routes};

#[input]
pub struct Address {
    #[validate(length(equal = 2))]
    pub country: String,
}

#[derive(
    nest_rs::core::__private::serde::Deserialize,
    nest_rs::core::__private::schemars::JsonSchema,
)]
#[serde(crate = "nest_rs::core::__private::serde")]
#[schemars(crate = "nest_rs::core::__private::schemars")]
pub struct Slot(pub u32);

#[controller(path = "/orders")]
struct OrdersController;

#[routes]
impl OrdersController {
    #[post("/")]
    #[public]
    async fn create(&self, Json(stops): Json<Vec<(Slot, Address)>>) -> String {
        stops.len().to_string()
    }
}

fn main() {}
