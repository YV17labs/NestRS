//! Covers `src/site.rs`: of a reply whose row its caller may not read, what the route wrote
//! about that row leaves with it, and the status the route set stands.

use nest_rs_core::module;
use nest_rs_http::{IntoResponse, Json, Path, Response, StatusCode, controller, header, routes};

use crate::boot;

/// A wire row the caller's grants refuse, as one refuses while it is written.
struct Refusing;

impl serde::Serialize for Refusing {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        use nest_rs_core::__private::{AnswerRefusal, RefusedAnswer, refuse_answer};

        refuse_answer(RefusedAnswer::new(
            AnswerRefusal::Withheld,
            "widgets",
            "row_not_granted",
            |_, _, _| {},
        ));
        Err(serde::ser::Error::custom("refused"))
    }
}

#[controller(path = "/refused")]
struct RefusedController;

#[routes]
impl RefusedController {
    #[post("/{status}")]
    #[public]
    async fn refused(&self, status: Path<u16>) -> Response {
        let mut reply = Json(Refusing).into_response();
        for (name, value) in [
            (header::LOCATION, "/widgets/7"),
            (header::ETAG, "\"7\""),
            (header::CACHE_CONTROL, "public, max-age=60"),
            (header::SET_COOKIE, "last=7"),
        ] {
            reply
                .headers_mut()
                .insert(name, value.parse().expect("a value"));
        }
        if let Ok(status) = StatusCode::from_u16(status.0) {
            reply.set_status(status);
        }
        reply
    }
}

#[module(providers = [RefusedController])]
struct RefusedModule;

#[tokio::test]
async fn a_refused_reply_holds_no_header_its_route_wrote_and_the_status_it_set() {
    let client = boot::<RefusedModule>().await;
    for (written, answered) in [(0, 403), (201, 201), (303, 303)] {
        let answer = client.post(format!("/refused/{written}")).send().await.0;

        assert_eq!(answer.status().as_u16(), answered);
        for name in [
            header::LOCATION,
            header::ETAG,
            header::CACHE_CONTROL,
            header::SET_COOKIE,
        ] {
            assert_eq!(answer.headers().get(&name), None, "{written}: {name}");
        }
        let kind = &answer.headers()[header::CONTENT_TYPE];
        assert_eq!(kind, "application/problem+json", "{written}");
    }
}
