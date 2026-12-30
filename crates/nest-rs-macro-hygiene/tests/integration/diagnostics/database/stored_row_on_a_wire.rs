//! A stored row crosses no wire, whatever holds it and whether its entity exposes something or not:
//! not in a reply, a message, a tool's answer or a job, and it is read from no body.

use std::collections::BTreeMap;

use nest_rs::core::{input, output};
use nest_rs::http::{Json, controller, routes};
use nest_rs::mcp::{McpError, Parameters, mcp, tools};
use nest_rs::queue::queue;
use nest_rs::ws::{gateway, messages};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
    pub author_email: String,
}

#[entity]
pub struct Audit {
    pub id: i64,
}

#[controller(path = "/posts")]
pub struct PostsController;

#[routes]
impl PostsController {
    #[get("/")]
    #[public]
    fn answered(&self) -> Json<Vec<Post>> {
        loop {}
    }

    #[post("/")]
    #[public]
    fn read(&self, Json(_row): Json<Post>) {}
}

#[gateway(path = "/posts")]
pub struct PostsGateway;

#[messages]
impl PostsGateway {
    #[subscribe_message("post.answered")]
    #[public]
    async fn answered(&self) -> Post {
        loop {}
    }
}

#[mcp]
pub struct PostsTool;

#[tools]
impl PostsTool {
    #[tool(description = "Answers a row")]
    #[public]
    fn answered(&self) -> Result<nest_rs::mcp::Json<Post>, McpError> {
        loop {}
    }

    #[tool(description = "Reads a row")]
    #[public]
    fn read(&self, Parameters(_row): Parameters<Post>) -> Result<String, McpError> {
        loop {}
    }
}

#[queue(name = "posts", job = Post)]
pub struct PostsQueue;

#[output]
pub struct PageDto {
    pub rows: BTreeMap<String, Post>,
}

#[input]
pub struct PostDto {
    pub row: Option<Post>,
}

fn by_hand(post: &Post, audit: Audit) {
    let _ = serde_json::to_value((1, post));
    let _ = serde_json::json!({ "audit": audit });
    let _ = serde_json::from_str::<Audit>("{}");
}

fn main() {}
