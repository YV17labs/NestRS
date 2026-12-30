use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use nest_rs::http::header;
use nest_rs::testing::TestApp;
use nest_rs::testing::ws::WsApp;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;

use api::ApiModule;
use features::{Role, Subject};

use crate::{HANGS, ORG_ID, claims, client};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const SUBSCRIBE: &str = "subscription { postPublished { id title orgId status } }";

async fn connect(app: &WsApp, authorization: Option<&str>) -> Socket {
    let mut request = app
        .url("/graphql")
        .into_client_request()
        .expect("valid websocket url");
    if let Some(authorization) = authorization {
        request.headers_mut().insert(
            header::AUTHORIZATION,
            authorization.parse().expect("valid bearer header"),
        );
    }
    request.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        "graphql-transport-ws".parse().expect("valid protocol"),
    );
    tokio_tungstenite::connect_async(request)
        .await
        .expect("the served api upgrades")
        .0
}

async fn send(socket: &mut Socket, message: Value) {
    socket
        .send(Message::Text(message.to_string().into()))
        .await
        .expect("send a graphql-ws message");
}

async fn next_message(socket: &mut Socket) -> Option<Value> {
    loop {
        match tokio::time::timeout(HANGS, socket.next()).await {
            Err(_) | Ok(None) => return None,
            Ok(Some(Ok(Message::Text(text)))) => {
                return Some(serde_json::from_str(&text).expect("a graphql-ws message is JSON"));
            }
            Ok(Some(Ok(Message::Close(_)))) => return None,
            Ok(Some(Ok(_))) => continue,
            Ok(Some(Err(err))) => panic!("socket error: {err}"),
        }
    }
}

async fn subscribe(app: &WsApp, authorization: Option<&str>, id: &str) -> Socket {
    let mut socket = connect(app, authorization).await;
    send(&mut socket, json!({ "type": "connection_init" })).await;
    let ack = next_message(&mut socket).await.expect("a connection_ack");
    assert_eq!(ack["type"], "connection_ack", "{ack}");
    send(
        &mut socket,
        json!({ "id": id, "type": "subscribe", "payload": { "query": SUBSCRIBE } }),
    )
    .await;
    socket
}

async fn next_item(socket: &mut Socket) -> Option<Value> {
    while let Some(message) = next_message(socket).await {
        match message["type"].as_str() {
            Some("next") => return Some(message["payload"].clone()),
            Some("complete") | Some("error") => return Some(message),
            _ => continue,
        }
    }
    None
}

async fn post_json(app: &WsApp, path: &str, authorization: &str, body: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("http://{}{path}", app.addr()))
        .header(header::AUTHORIZATION, authorization)
        .json(&body)
        .send()
        .await
        .expect("the served api answers");
    assert!(
        response.status().is_success(),
        "POST {path} failed: {}",
        response.status(),
    );
    response.json().await.expect("a JSON body")
}

async fn graphql(app: &WsApp, authorization: &str, query: String) -> Value {
    let body = post_json(app, "/graphql", authorization, json!({ "query": query })).await;
    assert!(
        body.get("errors").is_none(),
        "the operation succeeded: {body}",
    );
    body
}

async fn publish(app: &WsApp, author: &str, title: &str) {
    let post = json!({ "title": title, "body": "Big news" });
    let post = id_of(post_json(app, "/posts", author, post).await);
    let query = format!("mutation {{ publishPost(id: \"{post}\") {{ id status }} }}");
    graphql(app, author, query).await;
}

async fn publish_until_heard(app: &WsApp, author: &str, socket: &mut Socket) -> Value {
    let publishing = async {
        loop {
            publish(app, author, "Subscribed").await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        item = next_item(socket) => item.expect("a published post is heard"),
        () = publishing => unreachable!("it publishes until one is heard"),
    }
}

fn id_of(created: Value) -> Uuid {
    created["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .expect("the id of the row it created")
}

async fn serve() -> WsApp {
    TestApp::builder()
        .module::<ApiModule>()
        .ephemeral_database::<migrations::Migrator>()
        .ephemeral_signing_key()
        .build_ws()
        .await
        .expect("ApiModule serves on a real port against a throwaway database")
}

#[tokio::test]
async fn an_anonymous_subscriber_is_refused_at_subscribe() {
    let app = serve().await;

    let mut socket = subscribe(&app, None, "anonymous").await;

    let refused = next_item(&mut socket)
        .await
        .expect("the refusal is delivered");
    assert_eq!(
        refused["errors"][0]["extensions"]["code"], "UNAUTHENTICATED",
        "{refused}",
    );

    app.close().await;
}

#[tokio::test]
async fn a_subscriber_reads_only_the_published_posts_its_ability_allows() {
    let app = serve().await;
    let sign = |org_id: Uuid, sub: Subject| app.bearer(&claims(org_id, Role::Admin, sub));

    let bootstrap = sign(ORG_ID, client());
    let org_a = id_of(post_json(&app, "/orgs", &bootstrap, json!({ "name": "SubAcme" })).await);
    let org_b = id_of(post_json(&app, "/orgs", &bootstrap, json!({ "name": "SubGlobex" })).await);

    let author_in = async |org_id: Uuid| {
        let user = json!({ "name": "Author", "email": format!("author@{org_id}.test") });
        let user = post_json(&app, "/users", &sign(org_id, client()), user).await;
        sign(org_id, Subject::User(id_of(user)))
    };
    let author_a = author_in(org_a).await;
    let author_b = author_in(org_b).await;

    let mut reader_a = subscribe(&app, Some(&author_a), "a").await;
    let mut reader_b = subscribe(&app, Some(&author_b), "b").await;
    let item = publish_until_heard(&app, &author_a, &mut reader_a).await;
    assert_eq!(
        item["data"]["postPublished"]["title"], "Subscribed",
        "{item}",
    );
    assert_eq!(
        item["data"]["postPublished"]["status"], "PUBLISHED",
        "{item}",
    );

    let mut heard = vec![publish_until_heard(&app, &author_b, &mut reader_b).await];
    publish(&app, &author_a, "Elsewhere").await;
    publish(&app, &author_b, "Last").await;
    while heard[heard.len() - 1]["data"]["postPublished"]["title"] != "Last" {
        let item = next_item(&mut reader_b).await;
        heard.push(item.expect("each post its own org publishes is heard"));
    }
    for item in &heard {
        assert_eq!(
            item["data"]["postPublished"]["orgId"],
            org_b.to_string(),
            "a post from another org never reaches this subscriber: {item}",
        );
    }

    app.close().await;
}
