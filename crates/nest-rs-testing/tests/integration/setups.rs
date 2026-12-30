//! Every first-party module owning a config imported twice — bare, pinned
//! through its `for_root`, the two together in both orders — boots wired as if
//! imported once, or refuses naming both pins: a feature declaring its
//! dependency bare beside the app's own pin never wires the app twice. A last
//! table boots what a framework module provides under its own type, each held
//! there and stating it.

use std::time::Duration;

use nest_rs_authn::{AuthnConfig, AuthnModule, JwtService};
use nest_rs_config::Environment;
use nest_rs_core::{
    App, AppLifecycle, CloseContribution, Container, ContestedDeclarationError, Discovery,
    Instanced, Module, ProviderResidency, TransportContribution, WiringContribution, instance,
    module,
};
use nest_rs_database::__private::{DatabaseConfig, DatabaseModule, DatabasePool};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey, EncryptionModule};
use nest_rs_geoip::{GeoIp, GeoIpConfig, GeoIpModule};
use nest_rs_graphql::{GraphqlConfig, GraphqlModule};
use nest_rs_health::{HealthConfig, HealthModule};
use nest_rs_http::{
    HttpConfig, HttpControllerMeta, HttpEndpointMeta, HttpFallbackMeta, HttpModule,
};
use nest_rs_mail::{MailConfig, MailModule, Mailer};
use nest_rs_mcp::{McpConfig, McpIdentity, McpModule};
use nest_rs_oauth_client::{OAuthClient, OAuthClientConfig, OAuthClientModule};
use nest_rs_oauth_resource::{OAuthResourceConfig, OAuthResourceModule, ProtectedResourceMetadata};
use nest_rs_oauth_server::{OAuthServerConfig, OAuthServerModule, RegisteredClient};
use nest_rs_openapi::{OpenApiConfig, OpenApiModule};
use nest_rs_opentelemetry::{Metrics, OpenTelemetryModule};
use nest_rs_queue::{
    BoundConsumer, Jobs, QueueConfig, QueueModule, QueueOutboxConfig, QueueOutboxModule,
};
use nest_rs_redis::{
    RedisConfig, RedisConnection, RedisModule, RedisQueueConfig, RedisQueueModule,
    RedisQueueProducer,
};
use nest_rs_resilience::{ResilienceConfig, ResilienceModule, ResiliencePolicy};
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmModule};
use nest_rs_server_timing::{ServerTimingConfig, ServerTimingModule};
use nest_rs_static_files::{Embedded, StaticFilesConfig, StaticFilesModule};
use nest_rs_storage::{Storage, StorageConfig, StorageModule};
use nest_rs_testing::{HeadlessApp, MailCapture, TestAppBuilder};
use nest_rs_throttler::{Throttle, ThrottlerConfig, ThrottlerModule};
use nest_rs_ws::{WsConfig, WsModule, WsServer};

/// What a row seeds into every app it boots, so its resource opens in process,
/// and the root a module requires beside it.
type Seeds = fn(TestAppBuilder) -> TestAppBuilder;

/// What an app wired once per app: the kernel's steps and the HTTP surfaces.
#[derive(Debug, PartialEq, Eq)]
struct Wiring {
    transports: Vec<String>,
    wirings: Vec<&'static str>,
    closes: Vec<String>,
    controllers: usize,
    endpoints: usize,
    fallbacks: usize,
}

impl Wiring {
    fn of(container: &Container) -> Self {
        let discovery = Discovery::new(container);
        Self {
            transports: discovery
                .meta::<TransportContribution>()
                .iter()
                .map(|found| found.meta.name().to_owned())
                .collect(),
            wirings: discovery
                .meta::<WiringContribution>()
                .iter()
                .map(|found| found.meta.name())
                .collect(),
            closes: discovery
                .meta::<CloseContribution>()
                .iter()
                .map(|found| found.meta.name().to_owned())
                .collect(),
            controllers: discovery.meta::<HttpControllerMeta>().len(),
            endpoints: discovery.meta::<HttpEndpointMeta>().len(),
            fallbacks: discovery.meta::<HttpFallbackMeta>().len(),
        }
    }
}

/// `M`'s app, booted over `seeds`.
async fn booted<M: Module>(seeds: Seeds) -> HeadlessApp {
    seeds(HeadlessApp::builder())
        .module::<M>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{} boots: {refused:#}", std::any::type_name::<M>()))
}

/// How `M`'s app is wired once booted over `seeds`.
async fn wiring<M: Module>(seeds: Seeds) -> Wiring {
    Wiring::of(booted::<M>(seeds).await.container())
}

/// `T`, which a framework module provides under its own type, is held there and
/// says so.
fn held<T: ProviderResidency + Send + Sync + 'static>(container: &Container) {
    const { assert!(T::SINGLETON) };
    assert!(
        container.get::<T>().is_some(),
        "{} is held under its own type",
        std::any::type_name::<T>(),
    );
}

/// `refused` is a contest naming `root`'s imports at `first` and `second`.
fn names_both_imports(refused: &anyhow::Error, root: &str, [first, second]: [usize; 2]) {
    let contested = refused
        .downcast_ref::<ContestedDeclarationError>()
        .unwrap_or_else(|| panic!("{root}: not the contest: {refused:#}"));
    assert!(
        contested
            .first
            .ends_with(&format!("at `imports[{first}]` of `{root}`"))
            && contested
                .second
                .ends_with(&format!("at `imports[{second}]` of `{root}`")),
        "{root}: both imports are named: {contested}",
    );
}

/// `M`'s boot is refused as a contest naming its two imports, `M`'s first
/// and second, before any factory runs.
async fn contested<M: Module>(seeds: Seeds, root: &str) {
    let Err(refused) = seeds(HeadlessApp::builder())
        .module::<M>()
        .build_headless()
        .await
    else {
        panic!("{root} must not boot: two imports declare one value");
    };
    names_both_imports(&refused, root, [0, 1]);
}

/// A row of the table: the module imported bare, and pinned through its
/// `for_root`.
macro_rules! imported_twice {
    ($row:ident, seeds = $seeds:expr, bare = [$($b:tt)*], pinned = [$($p:tt)*] $(,)?) => {
        mod $row {
            use super::*;

            #[module(imports = [$($b)*])]
            struct OnceBare;

            #[module(imports = [$($p)*])]
            struct OncePinned;

            #[module(imports = [$($b)*, $($b)*])]
            struct TwiceBare;

            #[module(imports = [$($b)*, $($p)*])]
            struct BareThenPinned;

            #[module(imports = [$($p)*, $($b)*])]
            struct PinnedThenBare;

            #[module(imports = [$($p)*, $($p)*])]
            struct TwicePinned;

            #[tokio::test]
            async fn imported_twice_wires_once_or_names_both_imports() {
                let seeds: Seeds = $seeds;
                assert_eq!(
                    wiring::<TwiceBare>(seeds).await,
                    wiring::<OnceBare>(seeds).await,
                    "TwiceBare",
                );
                let pinned = wiring::<OncePinned>(seeds).await;
                assert_eq!(wiring::<BareThenPinned>(seeds).await, pinned, "BareThenPinned");
                assert_eq!(wiring::<PinnedThenBare>(seeds).await, pinned, "PinnedThenBare");
                contested::<TwicePinned>(seeds, "TwicePinned").await;
            }
        }
    };
}

fn unseeded(app: TestAppBuilder) -> TestAppBuilder {
    app
}

fn pinned_http() -> HttpConfig {
    HttpConfig {
        port: 3999,
        ..HttpConfig::default()
    }
}

fn pinned_openapi() -> OpenApiConfig {
    OpenApiConfig {
        enabled: nest_rs_config::Surface::Open,
        ..OpenApiConfig::default()
    }
}

fn pinned_static_files() -> StaticFilesConfig {
    StaticFilesConfig {
        root: Some(env!("CARGO_MANIFEST_DIR").into()),
        ..StaticFilesConfig::default()
    }
}

fn pinned_authn() -> AuthnConfig {
    AuthnConfig {
        secret: Some("setups-secret-padded-to-thirty-two".into()),
        issuer: Some("https://auth.example".into()),
        audience: Some("https://api.example".into()),
        ..AuthnConfig::default()
    }
}

fn pinned_oauth_server() -> OAuthServerConfig<()> {
    OAuthServerConfig {
        clients: vec![RegisteredClient::new(
            "setups-client",
            "setups-secret",
            ["setups:read"],
            ["https://api.example.com"],
            (),
        )],
    }
}

fn pinned_oauth_client() -> OAuthClientConfig {
    OAuthClientConfig {
        client_id: "setups-client".into(),
        client_secret: "setups-secret".into(),
        auth_url: "https://provider.example/authorize".into(),
        token_url: "https://provider.example/token".into(),
        redirect_url: "https://app.example/callback".into(),
        userinfo_url: "https://provider.example/userinfo".into(),
        scopes: vec!["read:user".into()],
        ..OAuthClientConfig::default()
    }
}

fn pinned_oauth_resource() -> OAuthResourceConfig {
    OAuthResourceConfig {
        resource: Some("https://api.example".into()),
        authorization_servers: vec!["https://auth.example".into()],
        ..OAuthResourceConfig::default()
    }
}

fn pinned_storage() -> StorageConfig {
    StorageConfig {
        url: "memory:///".into(),
        ..StorageConfig::default()
    }
}

fn pinned_mail() -> MailConfig {
    MailConfig {
        url: "memory:///".into(),
        from: "setups@acme.test".parse().ok(),
        ..MailConfig::default()
    }
}

fn pinned_encryption() -> EncryptionConfig {
    EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    }
}

imported_twice!(
    http,
    seeds = unseeded,
    bare = [HttpModule],
    pinned = [HttpModule::for_root(pinned_http())],
);

imported_twice!(
    graphql,
    seeds = unseeded,
    bare = [GraphqlModule],
    pinned = [GraphqlModule::for_root(GraphqlConfig::default())],
);

imported_twice!(
    openapi,
    seeds = unseeded,
    bare = [OpenApiModule],
    pinned = [OpenApiModule::for_root(pinned_openapi())],
);

imported_twice!(
    mcp,
    seeds = unseeded,
    bare = [McpModule],
    pinned = [McpModule::for_root(McpConfig::default())],
);

imported_twice!(
    queue,
    seeds = unseeded,
    bare = [QueueModule],
    pinned = [QueueModule::for_root(QueueConfig::default())],
);

imported_twice!(
    outbox,
    seeds = unseeded,
    bare = [QueueOutboxModule],
    pinned = [QueueOutboxModule::for_root(QueueOutboxConfig::default())],
);

imported_twice!(
    ws,
    seeds = unseeded,
    bare = [WsModule],
    pinned = [WsModule::for_root(WsConfig::default())],
);

imported_twice!(
    health,
    seeds = unseeded,
    bare = [HealthModule],
    pinned = [HealthModule::for_root(HealthConfig::default())],
);

imported_twice!(
    server_timing,
    seeds = unseeded,
    bare = [ServerTimingModule],
    pinned = [ServerTimingModule::for_root(ServerTimingConfig::default())],
);

imported_twice!(
    geoip,
    seeds = unseeded,
    bare = [GeoIpModule],
    pinned = [GeoIpModule::for_root(GeoIpConfig::default())],
);

imported_twice!(
    static_files,
    seeds = |app| app.provide(pinned_static_files()),
    bare = [StaticFilesModule],
    pinned = [StaticFilesModule::for_root(pinned_static_files())],
);

imported_twice!(
    storage,
    seeds = |app| app.provide(pinned_storage()),
    bare = [StorageModule],
    pinned = [StorageModule::for_root(pinned_storage())],
);

imported_twice!(
    mail,
    seeds = |app| app.provide(pinned_mail()),
    bare = [MailModule],
    pinned = [MailModule::for_root(pinned_mail())],
);

imported_twice!(
    mail_instance,
    seeds = |app| app.provide(Instanced::<Cache, MailConfig>::from(pinned_mail())),
    bare = [MailModule<Cache>],
    pinned = [MailModule::for_root((Cache, pinned_mail()))],
);

imported_twice!(
    encryption,
    seeds = |app| app.provide(pinned_encryption()),
    bare = [EncryptionModule],
    pinned = [EncryptionModule::for_root(pinned_encryption())],
);

imported_twice!(
    resilience,
    seeds = unseeded,
    bare = [ResilienceModule],
    pinned = [ResilienceModule::for_root(ResilienceConfig::default())],
);

imported_twice!(
    resilience_instance,
    seeds = unseeded,
    bare = [ResilienceModule<Cache>],
    pinned = [ResilienceModule::for_root((
        Cache,
        ResilienceConfig::default()
    ))],
);

imported_twice!(
    throttler,
    seeds = unseeded,
    bare = [ThrottlerModule],
    pinned = [ThrottlerModule::for_root(ThrottlerConfig::default())],
);

imported_twice!(
    authn,
    seeds = |app| app.provide(pinned_authn()),
    bare = [AuthnModule],
    pinned = [AuthnModule::for_root(pinned_authn())],
);

imported_twice!(
    oauth_client,
    seeds = |app| {
        app.provide(pinned_oauth_client())
            .provide(pinned_encryption())
    },
    bare = [OAuthClientModule],
    pinned = [OAuthClientModule::for_root(pinned_oauth_client())],
);

imported_twice!(
    oauth_server,
    seeds = |app| app.provide(pinned_oauth_server()),
    bare = [OAuthServerModule<()>],
    pinned = [OAuthServerModule::for_root(pinned_oauth_server())],
);

/// The token verifier `OAuthResourceModule` binds to its resource, which an app
/// imports beside it: a second root, so the row's contest stays at its own
/// imports.
#[module(imports = [AuthnModule])]
struct ProtectedVerifier;

imported_twice!(
    oauth_resource,
    seeds = |app| {
        app.provide(pinned_oauth_resource())
            .provide(pinned_authn())
            .module::<ProtectedVerifier>()
    },
    bare = [OAuthResourceModule],
    pinned = [OAuthResourceModule::for_root(pinned_oauth_resource())],
);

imported_twice!(
    seaorm,
    seeds = |app| {
        app.provide(nest_rs_seaorm::sea_orm::DatabaseConnection::default())
            .provide(SeaOrmConfig::default())
    },
    bare = [SeaOrmModule],
    pinned = [SeaOrmModule::for_root(SeaOrmConfig::default())],
);

fn pinned_database() -> DatabaseConfig {
    DatabaseConfig {
        url: "postgres://nestrs@127.0.0.1:1/nowhere".into(),
        ..DatabaseConfig::default()
    }
}

imported_twice!(
    database,
    seeds = |app| {
        app.provide(DatabasePool::new(&pinned_database()).expect("it dials nothing"))
            .provide(DatabaseConfig::default())
    },
    bare = [DatabaseModule],
    pinned = [DatabaseModule::for_root(DatabaseConfig::default())],
);

#[module(imports = [SeaOrmDatabaseModule])]
struct BindingAlone;

#[module(imports = [SeaOrmModule, SeaOrmDatabaseModule])]
struct BindingBesideItsResource;

#[module(imports = [SeaOrmDatabaseModule, SeaOrmModule::for_root(SeaOrmConfig::default())])]
struct BindingThenPinnedResource;

#[module(imports = [SeaOrmModule::for_root(SeaOrmConfig::default()), SeaOrmDatabaseModule])]
struct PinnedResourceThenBinding;

/// The closes `M`'s app wires, sorted: which runs first is read off what was
/// installed last, whatever the order the imports attached them in.
async fn closes<M: Module>() -> Vec<String> {
    let seeds: Seeds = |app| {
        app.provide(nest_rs_seaorm::sea_orm::DatabaseConnection::default())
            .provide(SeaOrmConfig::default())
    };
    let mut closes = wiring::<M>(seeds).await.closes;
    closes.sort();
    closes
}

/// A binding wires the resource it runs on, and a root naming that resource,
/// bare or pinned, wires it no second time.
#[tokio::test]
async fn a_binding_wires_its_resource_once_however_the_root_names_it() {
    let alone = closes::<BindingAlone>().await;
    assert_eq!(alone, ["DatabaseConnection", "Settles"]);
    assert_eq!(closes::<BindingBesideItsResource>().await, alone);
    assert_eq!(closes::<BindingThenPinnedResource>().await, alone);
    assert_eq!(closes::<PinnedResourceThenBinding>().await, alone);
}

/// A row of the second table: `$import` alone attaches the HTTP transport its
/// surface mounts on, so an app importing it serves it with no import of
/// `HttpModule` of its own.
macro_rules! mounts_on_http {
    ($row:ident, seeds = $seeds:expr, import = [$($i:tt)*] $(,)?) => {
        mod $row {
            use super::*;

            #[module(imports = [$($i)*])]
            struct Alone;

            #[tokio::test]
            async fn attaches_the_http_transport_it_mounts_on() {
                let seeds: Seeds = $seeds;
                assert_eq!(wiring::<Alone>(seeds).await.transports, ["http"]);
            }
        }
    };
}

mod mounts_on_http {
    use super::*;

    mounts_on_http!(graphql, seeds = unseeded, import = [GraphqlModule]);

    mounts_on_http!(
        openapi,
        seeds = unseeded,
        import = [OpenApiModule::for_root(pinned_openapi())],
    );

    mounts_on_http!(mcp, seeds = unseeded, import = [McpModule]);

    mounts_on_http!(health, seeds = unseeded, import = [HealthModule]);

    mounts_on_http!(
        static_files,
        seeds = |app| app.provide(pinned_static_files()),
        import = [StaticFilesModule],
    );

    mounts_on_http!(
        oauth_resource,
        seeds = |app| {
            app.provide(pinned_oauth_resource())
                .provide(pinned_authn())
                .module::<ProtectedVerifier>()
        },
        import = [OAuthResourceModule],
    );
}

/// A row of the third table: `$import` alone holds each of `$held` under its own
/// type.
macro_rules! holds {
    ($row:ident, seeds = $seeds:expr, import = [$($i:tt)*], types = [$($held:ty),+ $(,)?] $(,)?) => {
        #[tokio::test]
        async fn $row() {
            #[module(imports = [$($i)*])]
            struct Alone;

            let seeds: Seeds = $seeds;
            let app = booted::<Alone>(seeds).await;
            $(held::<$held>(app.container());)+
        }
    };
}

mod holds {
    use super::*;

    holds!(
        core_and_config,
        seeds = unseeded,
        import = [HttpModule],
        types = [AppLifecycle, Environment],
    );

    holds!(
        opentelemetry,
        seeds = unseeded,
        import = [OpenTelemetryModule],
        types = [Metrics],
    );

    holds!(
        storage,
        seeds = |app| app.provide(pinned_storage()),
        import = [StorageModule],
        types = [Storage],
    );

    holds!(
        geoip,
        seeds = unseeded,
        import = [GeoIpModule],
        types = [GeoIp],
    );

    holds!(
        encryption,
        seeds = |app| app.provide(pinned_encryption()),
        import = [EncryptionModule],
        types = [Encrypter],
    );

    holds!(
        mail,
        seeds = |app| app.provide(pinned_mail()),
        import = [MailModule],
        types = [Mailer],
    );

    holds!(
        resilience,
        seeds = unseeded,
        import = [ResilienceModule, ResilienceModule<Cache>],
        types = [
            ResiliencePolicy,
            ResiliencePolicy<Cache>,
            Instanced<Cache, ResilienceConfig>,
        ],
    );

    holds!(
        throttler,
        seeds = unseeded,
        import = [ThrottlerModule],
        types = [Throttle]
    );

    holds!(
        authn,
        seeds = |app| app.provide(pinned_authn()),
        import = [AuthnModule],
        types = [JwtService],
    );

    holds!(
        oauth_client,
        seeds = |app| {
            app.provide(pinned_oauth_client())
                .provide(pinned_encryption())
        },
        import = [OAuthClientModule],
        types = [OAuthClient],
    );

    holds!(
        oauth_resource,
        seeds = |app| {
            app.provide(pinned_oauth_resource())
                .provide(pinned_authn())
                .module::<ProtectedVerifier>()
        },
        import = [OAuthResourceModule],
        types = [ProtectedResourceMetadata],
    );
}

/// What a module provides over a server, or for a host this suite boots none of.
const _: () = {
    assert!(<RedisConnection as ProviderResidency>::SINGLETON);
    assert!(<RedisQueueProducer as ProviderResidency>::SINGLETON);
    assert!(<Jobs as ProviderResidency>::SINGLETON);
    assert!(<BoundConsumer as ProviderResidency>::SINGLETON);
    assert!(<McpIdentity as ProviderResidency>::SINGLETON);
    assert!(<Embedded as ProviderResidency>::SINGLETON);
    assert!(<WsServer<Cache> as ProviderResidency>::SINGLETON);
    assert!(<MailCapture as ProviderResidency>::SINGLETON);
};

/// The boot of `M`, refused by its declarations before any factory opens a
/// Redis connection.
async fn declarations_of<M: Module>() -> anyhow::Error {
    let Err(refused) = App::builder().module::<M>().build().await else {
        panic!(
            "{} declares twice, which refuses before any connection opens",
            std::any::type_name::<M>()
        );
    };
    refused
}

#[instance]
struct Cache;

fn pinned_redis() -> RedisConfig {
    RedisConfig {
        connect_timeout: Duration::from_secs(2),
        ..RedisConfig::default()
    }
}

#[module(imports = [RedisModule::for_root(pinned_redis()), RedisModule::for_root(pinned_redis())])]
struct RedisTwicePinned;

#[module(imports = [
    RedisModule::for_root((Cache, pinned_redis())),
    RedisModule::for_root((Cache, pinned_redis())),
])]
struct RedisInstanceTwicePinned;

#[module(imports = [
    RedisModule,
    RedisModule::for_root(pinned_redis()),
    RedisModule<Cache>,
    RedisModule::for_root((Cache, pinned_redis())),
    RedisModule<Cache>,
])]
struct RedisEachInstancePinnedOnce;

#[module(imports = [
    RedisModule,
    RedisQueueModule::for_root(RedisQueueConfig::default()),
    RedisQueueModule::for_root(RedisQueueConfig::default()),
])]
struct RedisQueueTwicePinned;

/// One instance pinned twice is contested, the default's as a named one's;
/// two instances each pinned once never contest, nor does either's bare
/// import beside its pin.
#[tokio::test]
async fn a_redis_instance_pinned_twice_names_both_imports_and_two_instances_never_contest() {
    for (refused, root) in [
        (
            declarations_of::<RedisTwicePinned>().await,
            "RedisTwicePinned",
        ),
        (
            declarations_of::<RedisInstanceTwicePinned>().await,
            "RedisInstanceTwicePinned",
        ),
    ] {
        names_both_imports(&refused, root, [0, 1]);
    }
    // Booted or refused for the connection its server answers or not, never
    // for its declarations.
    if let Err(refused) = App::builder()
        .module::<RedisEachInstancePinnedOnce>()
        .build()
        .await
    {
        assert!(
            refused
                .downcast_ref::<ContestedDeclarationError>()
                .is_none(),
            "two instances each pinned once never contest: {refused:#}"
        );
    }
}

#[tokio::test]
async fn a_redis_binding_pinned_twice_names_both_imports() {
    names_both_imports(
        &declarations_of::<RedisQueueTwicePinned>().await,
        "RedisQueueTwicePinned",
        [1, 2],
    );
}
