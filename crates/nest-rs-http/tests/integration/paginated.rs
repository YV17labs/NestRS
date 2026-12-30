//! Covers `src/paginated.rs`: a `Paginated` answer links the next page on the
//! path the caller addressed with the query they sent, whoever returns it, the
//! last page links none, and its route documents the `Link` and the body off
//! the return type.

use nest_rs_core::{ContainerBuilder, Discoverable, Discovery, module};
use nest_rs_http::{
    ApiVersioning, HttpConfig, HttpControllerMeta, HttpEndpointMeta, IntoResponse, Json, Method,
    Paginated, Query, Result, controller, endpoint_fn, header, routes,
};
use nest_rs_testing::{TestApp, TestClient, TestResponse};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct After {
    after: Option<u32>,
}

#[controller(path = "/tracks")]
struct TracksController;

#[routes]
impl TracksController {
    #[get("/")]
    #[public]
    async fn list(&self, page: Query<After>) -> Result<Paginated<Json<Vec<u32>>>> {
        Ok(match page.0.after {
            None => Paginated::new(Json(vec![1, 2]), 2, Some(2)),
            Some(_) => Paginated::new(Json(vec![3]), 2, None::<u32>),
        })
    }
}

#[module(providers = [TracksController])]
struct TracksModule;

#[tokio::test]
async fn a_page_another_follows_links_it_under_the_global_prefix_and_the_last_links_none() {
    let client = crate::boot_on::<TracksModule>(HttpConfig {
        global_prefix: Some("/api".into()),
        ..HttpConfig::default()
    })
    .await;

    let first = client.get("/api/tracks").send().await;
    first.assert_status_is_ok();
    first.assert_header(header::LINK, "</api/tracks?first=2&after=2>; rel=\"next\"");
    first.assert_json([1, 2]).await;

    let last = client.get("/api/tracks?after=2").send().await;
    last.assert_status_is_ok();
    last.assert_header_is_not_exist(header::LINK);
}

#[tokio::test]
async fn the_document_reads_the_link_and_the_body_off_the_return_type() {
    let app = TestApp::for_module::<TracksModule>().await.expect("boots");
    let controllers = Discovery::new(app.container()).meta::<HttpControllerMeta>();
    let route = &controllers[0].meta.routes()[0];

    assert_eq!(route.success_status(), Some(200));
    assert!(route.sets_next_link());
    assert!(!route.sets_location());
    assert!(
        route.response().is_some(),
        "the body spelled inside `Paginated`"
    );
}

/// A self-mount paging what it lists, as a package's audit feed does.
struct FeedMount;

impl Discoverable for FeedMount {
    fn register(builder: ContainerBuilder) -> ContainerBuilder {
        builder.attach_meta::<FeedMount, HttpEndpointMeta>(
            HttpEndpointMeta::new(&crate::PUBLIC_MOUNT, "/feed", "feed", |_, routes| {
                routes.route(
                    Method::GET,
                    "/feed",
                    endpoint_fn(|_| async {
                        Ok(Paginated::new(Json(vec![1, 2]), 2, Some(2)).into_response())
                    }),
                );
            })
            .owned_by("FeedMount"),
        )
    }
}

#[module(providers = [FeedMount])]
struct FeedModule;

#[tokio::test]
async fn a_self_mounts_page_links_the_next_on_the_path_the_caller_addressed() {
    let client = crate::boot_on::<FeedModule>(HttpConfig {
        global_prefix: Some("/api".into()),
        ..HttpConfig::default()
    })
    .await;

    let first = client.get("/api/feed?tag=rust").send().await;

    first.assert_status_is_ok();
    first.assert_header(
        header::LINK,
        "</api/feed?tag=rust&first=2&after=2>; rel=\"next\"",
    );
}

type Pairs = Vec<(String, String)>;

/// Three pages, each answering the filter it read: the query's pairs but the
/// page's own.
fn filtered_page(query: Pairs) -> Paginated<Json<Pairs>> {
    let after = query.iter().find(|(name, _)| name == "after");
    let next = match after.map(|(_, cursor)| cursor.as_str()) {
        None | Some("") => Some("1"),
        Some("1") => Some("2"),
        Some(_) => None,
    };
    let filter = query
        .into_iter()
        .filter(|(name, _)| name != "first" && name != "after")
        .collect();
    Paginated::new(Json(filter), 2, next)
}

#[controller(path = "/shelf", version = "2")]
struct ShelfController;

#[routes]
impl ShelfController {
    #[get("/")]
    #[public]
    async fn list(&self, query: Query<Pairs>) -> Result<Paginated<Json<Pairs>>> {
        Ok(filtered_page(query.into_inner()))
    }
}

#[module(providers = [ShelfController])]
struct ShelfModule;

/// The target of the one `next` link `page` answers, read as RFC 8288 writes
/// it; `None` when it links none.
fn next_of(page: &TestResponse) -> Option<String> {
    let links: Vec<_> = page.0.headers().get_all(header::LINK).iter().collect();
    assert!(links.len() <= 1, "{links:?}");
    let link = links.first()?.to_str().expect("a header of ASCII alone");
    let target = link
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix(">; rel=\"next\""))
        .unwrap_or_else(|| panic!("one `next` link: {link}"));
    assert!(!target.contains(['<', '>', '"', ' ']), "{link}");
    Some(target.to_owned())
}

/// Walk the list from `start` by its links alone: what each page linked, every
/// page having read the filter the first one read.
async fn walked(client: &TestClient, start: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut filter: Option<Pairs> = None;
    let mut next = Some(start.to_owned());
    while let Some(target) = next {
        assert!(links.len() < 3, "the walk ends: {links:?}");
        let page = client.get(&target).send().await;
        page.assert_status_is_ok();
        next = next_of(&page);
        links.extend(next.clone());
        let read: Pairs = page.json().await.value().deserialize();
        assert_eq!(
            &read,
            filter.get_or_insert_with(|| read.clone()),
            "{target}"
        );
    }
    links
}

#[tokio::test]
async fn the_next_page_of_a_filtered_list_is_filtered() {
    let client = crate::boot::<ShelfModule>().await;

    for (query, kept) in [
        ("tag=a%20b&first=2&tag=c", "tag=a%20b&tag=c&"),
        ("tag=a+b", "tag=a+b&"),
        ("tag=&draft", "tag=&draft&"),
        (
            "tag=100%25%26x%3D1&q=caf%C3%A9",
            "tag=100%25%26x%3D1&q=caf%C3%A9&",
        ),
        // Its own two, however they are spelled, are said once.
        ("first=9&after=&tag=c&first=8", "tag=c&"),
        ("%66irst=9&tag=c&%61fter=", "tag=c&"),
        ("firsts=1&After=2&tag=after", "firsts=1&After=2&tag=after&"),
        ("&&tag=c&", "tag=c&"),
        ("", ""),
        // What a header's reader or a URI's would stop at.
        ("ids=1,2;3&t='x'", "ids=1,2;3&t='x'&"),
        (
            "tag=%3E%3B%20rel%3D%22prev%22%2C%20%3C/evil",
            "tag=%3E%3B%20rel%3D%22prev%22%2C%20%3C/evil&",
        ),
        ("tag=%0D%0Aset-cookie:x", "tag=%0D%0Aset-cookie:x&"),
        ("tag=café", "tag=caf%C3%A9&"),
        ("in[tag]={a|b}", "in%5Btag%5D=%7Ba%7Cb%7D&"),
    ] {
        assert_eq!(
            walked(&client, &format!("/v2/shelf?{query}")).await,
            [
                format!("/v2/shelf?{kept}first=2&after=1"),
                format!("/v2/shelf?{kept}first=2&after=2"),
            ],
            "{query}",
        );
    }

    // Past what a client or a proxy reads of a head by default, and sent whole.
    let long = "x".repeat(20_000);
    assert_eq!(
        walked(&client, &format!("/v2/shelf?tag={long}")).await[1],
        format!("/v2/shelf?tag={long}&first=2&after=2"),
    );
}

#[tokio::test]
async fn a_versioned_lists_next_page_is_filtered_under_its_prefix() {
    let on = |versioning| HttpConfig {
        global_prefix: Some("/api".into()),
        versioning,
        ..HttpConfig::default()
    };

    let by_path = crate::boot_on::<ShelfModule>(on(ApiVersioning::Uri)).await;
    let page = by_path.get("/api/v2/shelf?tag=c").send().await;
    page.assert_header(
        header::LINK,
        "</api/v2/shelf?tag=c&first=2&after=1>; rel=\"next\"",
    );

    // The selector rewrites the path it routes, never the one it links.
    let by_header = crate::boot_on::<ShelfModule>(on(ApiVersioning::Header)).await;
    let page = by_header
        .get("/api/shelf?tag=c")
        .header("x-api-version", "2")
        .send()
        .await;
    page.assert_header(
        header::LINK,
        "</api/shelf?tag=c&first=2&after=1>; rel=\"next\"",
    );
}
