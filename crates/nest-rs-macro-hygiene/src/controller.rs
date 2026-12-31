//! `#[controller]` + `#[routes]` + the response shapers, through the umbrella
//! alone: no HTTP library's line, and the wrapper's `Span::mixed_site()` locals
//! cannot be masked by a `Json(body)` destructure; and every layer a
//! controller and its routes bind.

use nest_rs::core::{Layer, UnitContext, async_trait, injectable, input};
use nest_rs::guards::{Denial, Guard, GuardFor};
use nest_rs::http::futures_util::stream;
use nest_rs::http::{ClientIp, Header, HttpView, SseEvent, SseStream, controller, routes};
use nest_rs::http::{Json, Multipart, Path, UploadedFile, upload};
use nest_rs::pipes::validator::ValidationError;
use nest_rs::pipes::{GlobalPipe, Trim};

/// A custom rule, naming `validator`'s error through the framework alone.
fn not_blank(name: &str) -> Result<(), ValidationError> {
    if name.trim().is_empty() {
        return Err(ValidationError::new("blank"));
    }
    Ok(())
}

#[input]
pub struct HygienePayload {
    #[pipe(Trim)]
    #[validate(custom(function = "not_blank"))]
    pub name: String,
    #[pipe(Trim)]
    pub nickname: Option<String>,
}

#[input]
pub struct HygieneHeaders {
    #[serde(rename = "X-Hygiene")]
    pub marker: Option<String>,
}

#[input]
pub struct HygieneForm {
    pub file: String,
}

#[upload]
pub struct HygieneUpload {
    #[pipe(Trim)]
    #[validate(custom(function = "not_blank"))]
    pub form: String,
    #[file(max_bytes = 1024, accept = ["image/png"])]
    pub file: Option<UploadedFile>,
}

/// A value `#[meta]` declares, read by type.
pub struct HygieneLimit(pub u32);

#[controller(path = "/hygiene")]
#[meta(HygieneLimit(100))]
#[use_interceptors(crate::pipeline::HygieneCache)]
pub struct HygieneController;

#[routes]
impl HygieneController {
    /// A body parameter under the wrapper's own local name, then an extractor
    /// that reads the request.
    #[post("/echo")]
    #[public]
    #[meta(HygieneLimit(10))]
    async fn echo(&self, Json(body): Json<HygienePayload>, ip: ClientIp) -> String {
        format!("{} {}", body.name, ip.ip)
    }

    /// A declared upload, a field under its emission's own local name.
    #[post("/declared-upload")]
    #[public]
    async fn declared_upload(&self, upload: HygieneUpload) -> String {
        format!("{} {}", upload.form, upload.file.is_some())
    }

    /// The same, under a response shaper's second emission path.
    #[get("/probe/{req}")]
    #[public]
    #[http_code(201)]
    #[response_header("x-hygiene", "ok")]
    async fn probe(&self, Path(req): Path<String>) -> String {
        req
    }

    /// `#[redirect]` is not a passthrough: `#[routes]` writes the whole
    /// handler body, a distinct emission.
    #[get("/moved")]
    #[public]
    #[redirect("/probe/moved", 308)]
    async fn moved(&self) {}

    /// `Header<T>` and `#[api(multipart = T)]` emit a `schema_of::<T>` and a
    /// `RequestBodyMeta`.
    #[post("/upload")]
    #[public]
    #[api(
        summary = "Upload a form",
        multipart = HygieneForm,
        response_content_type = "text/plain"
    )]
    async fn upload(&self, headers: Header<HygieneHeaders>, form: Multipart) -> String {
        let _ = form;
        headers.into_inner().marker.unwrap_or_default()
    }

    /// `#[sse]`: a streaming controller declares neither `futures-util` nor
    /// an HTTP library.
    #[sse("/events")]
    #[public]
    async fn events(&self) -> SseStream {
        SseStream::new(stream::iter([SseEvent::message("tick")]))
    }

    /// A route's own interceptor and exception filter: its site's layers.
    #[get("/sync")]
    #[public]
    #[use_interceptors(crate::pipeline::HygieneAudit)]
    #[use_exception_filters(crate::pipeline::HygieneUnitRefusal)]
    fn sync(&self) -> String {
        "sync".into()
    }

    /// `#[api(deprecated)]` and `#[api(error)]`: a deprecation wrapper and a
    /// declared schema.
    #[get("/legacy")]
    #[public]
    #[api(deprecated = "2026-10-08", error(503 = HygieneHeaders))]
    fn legacy(&self) -> String {
        "legacy".into()
    }

    #[cfg(feature = "seaorm")]
    #[get("/count")]
    #[authorize(nest_rs::authz::Read, crate::entity::Entity)]
    fn count(&self) -> String {
        "0".into()
    }

    /// What a caller with no credential reads, named.
    #[cfg(feature = "seaorm")]
    #[get("/public-count")]
    #[public(nest_rs::authz::Read, crate::entity::Entity)]
    fn public_count(&self) -> String {
        "0".into()
    }

    /// The same opening on a capability, which gates alone, on a stream too.
    #[cfg(feature = "authz")]
    #[get("/exports/open")]
    #[public(nest_rs::authz::Read, crate::capability::HygieneExports)]
    fn open_export(&self) -> String {
        "open".into()
    }

    #[cfg(feature = "authz")]
    #[sse("/exports/open/progress")]
    #[public(nest_rs::authz::Read, crate::capability::HygieneExports)]
    fn open_export_progress(&self) -> SseStream {
        SseStream::new(stream::iter([SseEvent::message("open")]))
    }

    /// A gate-only posture, on a route and on a stream alike.
    #[cfg(feature = "authz")]
    #[post("/exports")]
    #[authorize(nest_rs::authz::Manage, crate::capability::HygieneExports)]
    fn export(&self) -> String {
        "queued".into()
    }

    #[cfg(feature = "authz")]
    #[sse("/exports/progress")]
    #[authorize(nest_rs::authz::Manage, crate::capability::HygieneExports)]
    fn export_progress(&self) -> SseStream {
        SseStream::new(stream::iter([SseEvent::message("done")]))
    }

    /// A route compiled out takes its endpoint, mount, document entry and
    /// guard with it; the paths below do not exist.
    #[cfg(any())]
    #[get("/sync")]
    #[use_guards(crate::does_not_exist::Guard)]
    async fn compiled_out(
        &self,
        body: crate::does_not_exist::Body,
    ) -> crate::does_not_exist::Reply {
        crate::does_not_exist::answer(body)
    }
}

/// The versioned mount: a loop over `VERSIONS` and `#[version]`'s `const`
/// assertion are distinct emissions.
#[controller(path = "/hygiene-versioned", version = ["1", "2"])]
pub struct HygieneVersionedController;

#[routes]
impl HygieneVersionedController {
    #[get("/")]
    #[public]
    async fn list(&self) -> String {
        "list".into()
    }

    #[post("/")]
    #[public]
    #[version("2")]
    async fn create(&self) -> String {
        "created".into()
    }

    /// A versioned mount arm is one statement holding braces: the `authz`
    /// check stays under the route's `#[cfg]`, so `http` alone builds.
    #[cfg(feature = "seaorm")]
    #[get("/count")]
    #[version("2")]
    #[authorize(nest_rs::authz::Read, crate::entity::Entity)]
    fn count(&self) -> String {
        "0".into()
    }
}

/// Checks each request it is bound on.
#[injectable]
#[derive(Layer)]
pub struct HygieneRouteGuard;

#[async_trait]
impl Guard for HygieneRouteGuard {
    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for HygieneRouteGuard {}

/// Reads a body and changes nothing: the pipe a controller and a route bind.
#[injectable]
#[derive(Layer)]
pub struct HygieneBodyPipe;

impl GlobalPipe for HygieneBodyPipe {}

/// A guard, a pipe and an exception filter on the struct, and each route's
/// own beside them.
#[controller(path = "/hygiene-layered")]
#[use_guards(HygieneRouteGuard)]
#[use_pipes(HygieneBodyPipe)]
#[use_exception_filters(crate::pipeline::HygieneUnitRefusal)]
pub struct HygieneLayeredController;

#[routes]
impl HygieneLayeredController {
    #[post("/checked")]
    #[use_guards(HygieneRouteGuard)]
    #[use_pipes(HygieneBodyPipe)]
    async fn checked(&self, Json(body): Json<HygienePayload>) -> String {
        body.name
    }

    /// The struct's guard re-run on this route alone.
    #[get("/again")]
    #[force_guards(HygieneRouteGuard)]
    fn again(&self) -> String {
        "again".into()
    }
}

/// Under the lints a crate forbids to be told of a name it hides: the probe of an answer
/// opens it type by type, on the app's own line.
#[forbid(
    clippy::shadow_reuse,
    clippy::shadow_same,
    clippy::shadow_unrelated,
    clippy::similar_names
)]
pub mod shadowing {
    use nest_rs::http::{Json, controller, routes};

    #[controller(path = "/hygiene/shadowing")]
    pub struct HygieneShadowingController;

    #[routes]
    impl HygieneShadowingController {
        #[get("/")]
        #[public]
        async fn all(&self) -> Json<Vec<String>> {
            Json(Vec::new())
        }
    }
}

/// A route a macro writes around a type its caller spells: the two carry names apart.
macro_rules! listing {
    ($host:ident, $path:literal, $item:ty) => {
        #[controller(path = $path)]
        pub struct $host;

        #[routes]
        impl $host {
            #[get("/")]
            #[public]
            async fn all(&self) -> Json<$item> {
                Json(Default::default())
            }
        }
    };
}

listing!(HygieneListingController, "/hygiene/listing", Vec<String>);
