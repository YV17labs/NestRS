use laravel::http::Streamed;
use laravel::prelude::*;

use crate::services::{HelloService, Item, Message};

pub async fn ping() -> &'static str {
    "pong"
}

pub async fn show(hello: Inject<HelloService>) -> Json<Message> {
    Json(hello.greeting())
}

pub async fn layered(hello: Inject<HelloService>) -> Json<Message> {
    Json(hello.greeting())
}

pub async fn large(hello: Inject<HelloService>) -> Json<Vec<Item>> {
    Json(hello.items())
}

pub async fn echo(request: Request) -> laravel::Result<Json<Message>> {
    Ok(Json(request.parse()?))
}

pub async fn stream() -> Streamed {
    Streamed::channel(async |sender| {
        for _ in 0..16 {
            sender.send("chunk\n").await?;
        }

        Ok(())
    })
}
