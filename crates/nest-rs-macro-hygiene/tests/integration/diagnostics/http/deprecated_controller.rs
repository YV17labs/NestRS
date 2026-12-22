//! Rust's `#[deprecated]` on the controller struct deprecates a type no client
//! calls. Read nowhere, it would leave every route undeprecated in the document
//! and on the wire, so `#[controller]` refuses it and names the route's form.
//! rustc expands a `#[cfg_attr]` on the struct before the decorator reads it, so one
//! under a condition is refused where the condition holds, and nowhere else.

use nest_rs::http::{controller, routes};

#[controller(path = "/posts")]
#[deprecated(since = "2.1.0")]
struct PostsController;

#[routes]
impl PostsController {
    #[get("/")]
    #[public]
    async fn list(&self) -> String {
        String::new()
    }
}

#[controller(path = "/drafts")]
#[cfg_attr(all(), deprecated)]
struct DraftsController;

#[controller(path = "/comments")]
#[cfg_attr(any(), deprecated)]
struct CommentsController;

fn main() {}
