//! `#[http_code]` takes a final status code, and anything else is refused in one
//! sentence opening with the decorator: a string, a number outside the
//! three-digit range, one too large for a `u16`, no argument at all, and an
//! interim status, which no route ends on.

use nest_rs::http::{controller, routes};

#[controller(path = "/a")]
struct AController;

#[routes]
impl AController {
    #[post("/")]
    #[public]
    #[http_code("201")]
    async fn create(&self) -> String {
        String::new()
    }
}

#[controller(path = "/b")]
struct BController;

#[routes]
impl BController {
    #[post("/")]
    #[public]
    #[http_code(42)]
    async fn create(&self) -> String {
        String::new()
    }
}

#[controller(path = "/c")]
struct CController;

#[routes]
impl CController {
    #[post("/")]
    #[public]
    #[http_code(70000)]
    async fn create(&self) -> String {
        String::new()
    }
}

#[controller(path = "/d")]
struct DController;

#[routes]
impl DController {
    #[post("/")]
    #[public]
    #[http_code]
    async fn create(&self) -> String {
        String::new()
    }
}

#[controller(path = "/e")]
struct EController;

#[routes]
impl EController {
    #[post("/")]
    #[public]
    #[http_code(103)]
    async fn create(&self) -> String {
        String::new()
    }
}

fn main() {}
