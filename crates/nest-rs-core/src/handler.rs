//! [`Handler`], one dispatch site as its decorators declared it, the
//! [`Posture`] it declares, and the [`Reflector`] a layer reads it through.

use std::any::{Any, TypeId};
use std::fmt;
use std::sync::OnceLock;

use crate::error::DuplicateMetaError;
use crate::operation_log::Unit;

/// One dispatch site as its decorators declared it: built once, immutable, and
/// shared by every unit the site serves, so no layer can overwrite what was
/// declared.
///
/// A layer reaches it through
/// [`UnitContext::handler`](crate::UnitContext::handler) — the method and its
/// host in one value — and reads its metadata through
/// [`reflector`](Self::reflector).
pub struct Handler {
    declared: HandlerDeclaration,
    host: TypeId,
    // `type_name` is not `const`, so the name is read when asked.
    host_type_name: fn() -> &'static str,
    levels: OnceLock<MetaLevels>,
}

impl Handler {
    /// The unit of work this site runs as.
    pub fn unit(&self) -> Unit {
        self.declared.unit
    }

    /// The host provider's type: a controller, resolver, gateway, MCP host,
    /// processor, scheduled or listener host, or the mounting module's type
    /// for a self-mount.
    pub fn host(&self) -> TypeId {
        self.host
    }

    /// The host's ident, as its decorator wrote it: what a line says as `host`.
    pub fn host_name(&self) -> &'static str {
        self.declared.host_name
    }

    /// The Rust method dispatched to; empty for a framework endpoint (a
    /// self-mount, the fallback).
    pub fn method(&self) -> &'static str {
        self.declared.method
    }

    /// What the decorator declared a client addresses: the route template as
    /// written (without the app's prefix or version), the GraphQL field, the
    /// WS event, the MCP operation (a resource by its template), the queue,
    /// the job, the event type, the mount path. A self-mount its configuration
    /// moves (`/graphql`) keeps its default path here.
    pub fn address(&self) -> &'static str {
        self.declared.address
    }

    /// Who the site's declaration says may call it.
    pub fn posture(&self) -> Posture {
        self.declared.posture
    }

    /// Reads what was declared on this site.
    pub fn reflector(&self) -> Reflector<'_> {
        Reflector { handler: self }
    }

    /// The site's metadata, built by its declaration on the first read, or
    /// when its site composes, and kept for the process.
    fn levels(&self) -> &MetaLevels {
        self.levels.get_or_init(self.declared.meta)
    }

    /// Refuses a declaration holding two values of one type at one level,
    /// which no read could tell apart: the second would be read by nothing.
    /// `site` names the method's level, as the boot log names the site.
    pub(crate) fn refuse_duplicate_meta(&self, site: &str) -> Result<(), DuplicateMetaError> {
        let levels = self.levels();
        for (values, declared_on) in [(&levels.method, site), (&levels.host, self.host_name())] {
            if let Some(type_name) = written_twice(values) {
                return Err(DuplicateMetaError {
                    type_name,
                    declared_on: declared_on.to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// The type of the first value in `values` whose type an earlier one has.
fn written_twice(values: &[MetaValue]) -> Option<&'static str> {
    values.iter().enumerate().find_map(|(index, value)| {
        values[..index]
            .iter()
            .any(|earlier| earlier.type_id == value.type_id)
            .then_some(value.type_name)
    })
}

impl fmt::Debug for Handler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let declared = &self.declared;
        f.debug_struct("Handler")
            .field("unit", &declared.unit.name())
            .field("host", &declared.host_name)
            .field("method", &declared.method)
            .field("address", &declared.address)
            .field("posture", &declared.posture)
            .finish_non_exhaustive()
    }
}

/// Who a site's declaration says may call it: what `#[public]` and
/// `#[authorize]` compile to, read by a guard instead of a marker it could be
/// handed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Posture {
    /// `#[public]`: an authentication guard admits an anonymous caller.
    Public,
    /// `#[authorize(..)]`, or a site gated by its guards alone.
    Gated,
    /// An endpoint whose operations each declare their own posture
    /// (`/graphql`): an authentication guard admits an anonymous request,
    /// still verifying a presented credential.
    InBand,
    /// No caller: a queue attempt, a scheduled tick, an event listener.
    System,
}

/// Reads what was declared on a [`Handler`]: its `#[meta]` values by type and
/// its [`Posture`].
///
/// A value declared on the method overrides one of the same type declared on
/// its host.
#[derive(Clone, Copy, Debug)]
pub struct Reflector<'a> {
    handler: &'a Handler,
}

impl<'a> Reflector<'a> {
    /// The `M` declared on the method, else on its host.
    pub fn get<M: Any + Send + Sync>(&self) -> Option<&'a M> {
        self.get_all().next()
    }

    /// Every `M` declared, the method's first, then the host's.
    pub fn get_all<M: Any + Send + Sync>(&self) -> impl Iterator<Item = &'a M> + use<'a, M> {
        let levels = self.handler.levels();
        levels
            .method
            .iter()
            .chain(&levels.host)
            .filter_map(|value| value.value.downcast_ref::<M>())
    }

    /// The site's [`Posture`].
    pub fn posture(&self) -> Posture {
        self.handler.posture()
    }

    /// Whether the site is `#[public]`.
    pub fn is_public(&self) -> bool {
        self.posture() == Posture::Public
    }
}

/// A site's `#[meta]` values, the host's and the method's, as its declaration
/// builds them.
#[derive(Default)]
pub struct MetaLevels {
    /// Declared on the host: the struct, or the impl block a worker pair
    /// decorates.
    pub host: Vec<MetaValue>,
    /// Declared on the dispatched method.
    pub method: Vec<MetaValue>,
}

/// One `#[meta]` value as a level holds it, with its type's identity, which a
/// read matches and a duplicate is refused by.
pub struct MetaValue {
    value: Box<dyn Any + Send + Sync>,
    type_id: TypeId,
    type_name: &'static str,
}

/// What a decorator declares about one dispatch site, written into a `static`.
pub struct HandlerDeclaration {
    /// The unit the site runs as.
    pub unit: Unit,
    /// The host's ident, as its decorator wrote it, a literal: what a line says as `host`.
    pub host_name: &'static str,
    /// The dispatched method's name.
    pub method: &'static str,
    /// What a client addresses.
    pub address: &'static str,
    /// What `#[public]` and `#[authorize]` declared.
    pub posture: Posture,
    /// Builds the site's metadata, once: on the first read, or when its site
    /// composes.
    pub meta: fn() -> MetaLevels,
}

/// The [`Handler`] a declaration describes, in a `static`, for the host `Host`: the `TypeId`
/// and the type name it answers are both `Host`'s, so they name one type.
pub const fn declare_handler<Host: 'static>(declared: HandlerDeclaration) -> Handler {
    Handler {
        declared,
        host: TypeId::of::<Host>(),
        host_type_name: std::any::type_name::<Host>,
        levels: OnceLock::new(),
    }
}

/// The type of `handler`'s host as `std::any::type_name` spells it
/// (`features::posts::http::controller::PostsController`): what tells two hosts of one
/// ident apart where a string must, never the `host` a line says.
pub fn host_type_name(handler: &Handler) -> &'static str {
    (handler.host_type_name)()
}

/// Whether `handler` declares a `#[meta]`, its method's or its host's.
pub fn declares_meta(handler: &Handler) -> bool {
    declares_own_meta(handler) || !handler.levels().host.is_empty()
}

/// Whether the method of `handler` declares a `#[meta]`, whatever its host declares.
pub fn declares_own_meta(handler: &Handler) -> bool {
    !handler.levels().method.is_empty()
}

/// Whether the method of `handler` declares a `#[meta]` of type `M`, whatever its host declares.
pub fn declares_own_meta_of<M: Any>(handler: &Handler) -> bool {
    let of = TypeId::of::<M>();
    handler
        .levels()
        .method
        .iter()
        .any(|meta| meta.type_id == of)
}

/// One `#[meta]` value as a level holds it: shared by every unit its site
/// serves, so it is `Send + Sync`, and read by type, so it is `'static`.
pub fn meta_value<M: Any + Send + Sync>(value: M) -> MetaValue {
    MetaValue {
        value: Box::new(value),
        type_id: TypeId::of::<M>(),
        type_name: std::any::type_name::<M>(),
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::edge::Edge;
    use crate::operation_log::{Kind, Unit};

    const REQUEST: Unit = crate::operation_log::__private::declare_unit(
        "nest-rs-http",
        "nest_rs::http",
        Kind::Server,
        "http.request",
    );

    #[derive(Debug, PartialEq)]
    struct Throttle(u32);

    #[derive(Debug, PartialEq)]
    struct Audit(&'static str);

    struct PostsController;

    mod feature {
        pub(super) struct PostsController;
    }

    fn posts_levels() -> MetaLevels {
        MetaLevels {
            host: vec![meta_value(Throttle(100)), meta_value(Audit("posts"))],
            method: vec![meta_value(Throttle(10))],
        }
    }

    static CREATE: Handler = declare_handler::<PostsController>(HandlerDeclaration {
        unit: REQUEST,
        host_name: "PostsController",
        method: "create",
        address: "/posts",
        posture: Posture::Gated,
        meta: posts_levels,
    });

    #[test]
    fn a_handler_answers_what_its_site_declared() {
        assert_eq!(CREATE.unit(), REQUEST);
        assert_eq!(CREATE.unit().edge(), Some(Edge::Http));
        assert_eq!(CREATE.host(), TypeId::of::<PostsController>());
        assert_eq!(CREATE.host_name(), "PostsController");
        assert_eq!(CREATE.method(), "create");
        assert_eq!(CREATE.address(), "/posts");
        assert_eq!(CREATE.posture(), Posture::Gated);
    }

    #[test]
    fn two_hosts_of_one_ident_read_as_two_types() {
        static FEATURE: Handler = declare_handler::<feature::PostsController>(HandlerDeclaration {
            unit: REQUEST,
            host_name: "PostsController",
            method: "create",
            address: "/posts",
            posture: Posture::Gated,
            meta: MetaLevels::default,
        });

        assert_eq!(FEATURE.host_name(), CREATE.host_name());
        assert_eq!(FEATURE.host(), TypeId::of::<feature::PostsController>());
        assert_ne!(FEATURE.host(), CREATE.host());
        assert_eq!(
            host_type_name(&FEATURE),
            std::any::type_name::<feature::PostsController>()
        );
        assert_eq!(
            host_type_name(&CREATE),
            std::any::type_name::<PostsController>()
        );
        assert_ne!(host_type_name(&FEATURE), host_type_name(&CREATE));
    }

    /// Canary of `.claude/upstream/rustc.md`: `type_name`'s spelling is unspecified, and a
    /// rate-limit bucket's key holds it.
    #[test]
    fn upstream_type_name_still_spells_a_host_by_its_module_path() {
        assert_eq!(
            host_type_name(&CREATE),
            "nest_rs_core::handler::tests::PostsController"
        );
    }

    #[test]
    fn the_reflector_reads_the_methods_value_over_the_hosts() {
        let reflector = CREATE.reflector();
        assert_eq!(reflector.get::<Throttle>(), Some(&Throttle(10)));
        assert_eq!(reflector.get::<Audit>(), Some(&Audit("posts")));
        assert_eq!(reflector.get::<u8>(), None);
    }

    #[test]
    fn the_reflector_yields_every_value_the_methods_first() {
        let all: Vec<&Throttle> = CREATE.reflector().get_all::<Throttle>().collect();
        assert_eq!(all, [&Throttle(10), &Throttle(100)]);
        assert_eq!(CREATE.reflector().get_all::<u8>().count(), 0);
    }

    #[test]
    fn a_site_declares_meta_on_its_method_or_on_its_host() {
        const fn declaring(meta: fn() -> MetaLevels) -> Handler {
            declare_handler::<PostsController>(HandlerDeclaration {
                unit: REQUEST,
                host_name: "PostsController",
                method: "list",
                address: "/posts",
                posture: Posture::Gated,
                meta,
            })
        }

        assert!(declares_meta(&declaring(|| MetaLevels {
            host: vec![meta_value(Throttle(100))],
            method: Vec::new(),
        })));
        assert!(declares_meta(&declaring(|| MetaLevels {
            host: Vec::new(),
            method: vec![meta_value(Throttle(10))],
        })));
        assert!(!declares_meta(&declaring(MetaLevels::default)));
    }

    #[test]
    fn the_reflector_reads_the_posture_declared() {
        assert_eq!(CREATE.reflector().posture(), Posture::Gated);
        assert!(!CREATE.reflector().is_public());

        static HEALTH: Handler = declare_handler::<PostsController>(HandlerDeclaration {
            unit: REQUEST,
            host_name: "PostsController",
            method: "health",
            address: "/posts/health",
            posture: Posture::Public,
            meta: MetaLevels::default,
        });
        assert!(HEALTH.reflector().is_public());
        assert_eq!(HEALTH.reflector().get::<Throttle>(), None);
    }

    #[test]
    fn the_metadata_is_built_once_on_first_read() {
        static BUILT: AtomicUsize = AtomicUsize::new(0);
        fn counted() -> MetaLevels {
            BUILT.fetch_add(1, Ordering::SeqCst);
            MetaLevels {
                host: Vec::new(),
                method: vec![meta_value(Audit("counted"))],
            }
        }
        static COUNTED: Handler = declare_handler::<PostsController>(HandlerDeclaration {
            unit: REQUEST,
            host_name: "PostsController",
            method: "counted",
            address: "/counted",
            posture: Posture::Gated,
            meta: counted,
        });

        assert_eq!(BUILT.load(Ordering::SeqCst), 0, "declaring builds nothing");
        for _ in 0..3 {
            assert_eq!(COUNTED.reflector().get::<Audit>(), Some(&Audit("counted")));
        }
        assert_eq!(BUILT.load(Ordering::SeqCst), 1);
    }
}
