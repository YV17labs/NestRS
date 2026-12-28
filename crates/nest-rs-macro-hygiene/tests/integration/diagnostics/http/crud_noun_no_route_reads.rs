//! `plural` words the generated list's default summary; beside a list the block
//! writes by hand, or one `api` gives its own summary, nothing reads it: refused,
//! never a noun dropped without a word.

use nest_rs::http::{controller, crud};

#[controller(path = "/countries")]
struct CountriesController;

#[crud(service = CountriesService, plural = "countries")]
impl CountriesController {
    #[get("/")]
    #[public]
    async fn list(&self) -> String {
        String::new()
    }
}

#[controller(path = "/cities")]
struct CitiesController;

#[crud(
    service = CitiesService,
    ops = [list],
    plural = "cities",
    api(list(summary = "List every city")),
)]
impl CitiesController {}

fn main() {}
