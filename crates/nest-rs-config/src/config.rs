//! Namespaced, injectable configuration: the **type is the token**.
//!
//! A `#[config(namespace = "…")]` struct supplies its namespace, and the
//! decorator writes `from_env`, each field reading the
//! `<PREFIX>_<NAMESPACE>__*` variable its name spells. The config loads once at
//! boot and registers `Arc<T>`, injected directly by any provider.

use std::borrow::{Borrow, Cow};
use std::sync::Arc;

use nest_rs_core::{Container, Instance, ProviderResidency, Unnamed};
use validator::{Validate, ValidationErrors};

use crate::service::ConfigService;
use crate::source::MapSource;
use crate::{ConfigError, Result};

/// The `<DOMAIN>` in `<PREFIX>_<DOMAIN>__<KEY>`. Supplied by the
/// [`config`](macro@crate::config) macro from `#[config(namespace = "…")]`.
pub trait Namespaced {
    /// The `<DOMAIN>` segment of every `<PREFIX>_<DOMAIN>__<KEY>` this type reads.
    const NAMESPACE: &'static str;

    /// The struct that declares the namespace — its module path and ident, as
    /// the decorator writes it — compared against the link-time registry so a
    /// namespace two types declare is refused; empty on a hand-written impl,
    /// which then answers by its type name. Not API: may change in any release.
    #[doc(hidden)]
    const __DECLARATION: &'static str = "";
}

/// Read `C`'s namespace over `base`, recording which variables it claimed.
///
/// The seam every path into `from_env` takes, a discovery registry's included;
/// a free function so a `Config` impl cannot override it and leave the claim
/// registry. It fills the default instance; [`read_for`] fills a named one. It
/// refuses first a namespace another type declares too
/// ([`ConfigError::SharedNamespace`](crate::ConfigError)), a reader built for
/// another namespace than the one `C` declares, case aside
/// ([`ConfigError::ForeignNamespace`](crate::ConfigError)), and a key a crate
/// retired whose loss would weaken a policy
/// ([`ConfigError::Retired`](crate::ConfigError)), and runs the
/// unclaimed-variable report ([`crate::unclaimed`]) before a read error can end
/// the boot.
///
/// A config `main` loads itself, through a reader over another
/// [`ConfigSource`](crate::ConfigSource), takes it too, and seeds what it
/// answers: [`Config::from_env`] called alone is the overlay without these
/// refusals, so a retired key the source still holds would be dropped in
/// silence.
pub fn read<C: Config>(env: &ConfigService, base: C) -> Result<C> {
    read_for::<Unnamed, C>(env, base)
}

/// Read `C` for the instance `I` over `base`, as the container holds that
/// instance's `C`, so what it answers is seeded as it is.
///
/// [`read`] for an instance: its reader is built for the namespace
/// [`instance_namespace`](crate::instance_namespace) derives, any other refused,
/// the default instance's included. A marker whose namespace another declaration
/// holds is refused too ([`ConfigError::SharedInstance`](crate::ConfigError)). The
/// keys retired from the namespace `C` declares are refused under the instance's,
/// naming its variables.
///
/// ```
/// use nest_rs_config::{ConfigService, config, read_for};
/// use nest_rs_core::{Instanced, instance};
///
/// #[config(namespace = "bucket")]
/// #[derive(Clone, Debug, Default)]
/// pub struct BucketConfig {
///     pub name: String,
/// }
///
/// #[instance]
/// pub struct Backups;
///
/// let env = ConfigService::with_vars("bucket__backups", [("NAME", "backups")]);
/// let bucket: Instanced<Backups, BucketConfig> =
///     read_for::<Backups, _>(&env, BucketConfig::default())?;
/// assert_eq!(bucket.name, "backups");
/// # Ok::<(), nest_rs_config::ConfigError>(())
/// ```
pub fn read_for<I: Instance, C: Config>(env: &ConfigService, base: C) -> Result<I::Of<C>> {
    let namespace = crate::namespace::instance_namespace::<I>(C::NAMESPACE);
    crate::namespace::sole_instance::<I>(&namespace)?;
    read_under(env, &namespace, base).map(Into::into)
}

/// The one funnel: `C` over `base` through `env`, held to a reader of
/// `namespace`, the one the instance being filled reads.
fn read_under<C: Config>(env: &ConfigService, namespace: &str, base: C) -> Result<C> {
    crate::namespace::sole_declaration::<C>()?;
    crate::namespace::own_namespace::<C>(env.namespace(), namespace)?;
    let (value, claim) = crate::service::claiming::<C, _>(|| {
        crate::unclaimed::refuse_retired(env, C::NAMESPACE)?;
        C::from_env(env, base)
    });
    if env.reads_environment() {
        crate::unclaimed::after_read(env.namespace(), C::NAMESPACE, value.is_ok());
    }
    let value = value?;
    claim?;
    Ok(value)
}

/// Resolve `C` for the instance `I` and hold it as the container keys that
/// instance's `C`: the default instance through [`Config::resolve`], a named
/// one the same way under the namespace its name derives — every sentence
/// names the namespace read.
/// `pinned_by` is the import whose `for_root` pinned it, named by the report
/// of each variable the pin shadows.
pub(crate) fn resolve_instance<C: Config, I: Instance>(
    pinned: Option<C>,
    pinned_by: Option<String>,
) -> Result<I::Of<C>> {
    crate::service::pinned_by(pinned_by, || {
        if I::NAME.is_empty() {
            return C::resolve(pinned).map(Into::into);
        }
        let namespace = crate::namespace::instance_namespace::<I>(C::NAMESPACE);
        crate::namespace::sole_instance::<I>(&namespace)?;
        resolve_under(namespace, pinned).map(Into::into)
    })
}

/// The checks a read of `namespace` runs, on `value` nobody read: every bound
/// over the value itself — an empty source answers each variable unset, so
/// the read keeps the value and holds it to its range — then `validate()`.
fn check_under<C: Config>(namespace: &str, value: &C) -> Result<()> {
    let unset = ConfigService::with_source(namespace, Arc::new(MapSource::default()));
    read_under(&unset, namespace, value.clone())?
        .validate()
        .map_err(|errors| invalid::<C>(namespace.to_owned(), errors))
}

/// The refusal of `C`'s value read under `namespace`, naming the variable of
/// each failing field.
fn invalid<C: Config>(
    namespace: impl Into<Cow<'static, str>>,
    errors: ValidationErrors,
) -> ConfigError {
    ConfigError::Validation {
        namespace: namespace.into(),
        errors,
        whole_fields: C::__WHOLE_FIELDS,
    }
}

/// Hold the `C` seeded for the instance `I` to the checks a read one passes:
/// what the factory drain runs where the seed makes `C`'s factory skip.
pub(crate) fn check_seed<C: Config, I: Instance>(container: &Container) -> anyhow::Result<()> {
    let Some(seeded) = container.get::<I::Of<C>>() else {
        return Ok(());
    };
    let seeded: &C = (*seeded).borrow();
    let namespace = crate::namespace::instance_namespace::<I>(C::NAMESPACE);
    check_under(&namespace, seeded).map_err(anyhow::Error::from)
}

/// The environment of `namespace` overlaid on `pinned`, or on `C::default()`,
/// then validated.
fn resolve_under<C: Config>(namespace: Cow<'static, str>, pinned: Option<C>) -> Result<C> {
    let env = ConfigService::for_namespace(&namespace);
    let (env, base) = match pinned {
        Some(pinned) => (env.over_pinned(), pinned),
        None => (env, C::default()),
    };
    let config = read_under(&env, &namespace, base)?;
    config
        .validate()
        .map_err(|errors| invalid::<C>(namespace, errors))?;
    Ok(config)
}

/// A namespaced configuration type.
///
/// [`from_env`](Self::from_env) is the field-by-field overlay of
/// `<PREFIX>_<NAMESPACE>__<KEY>` variables over a base value, which `#[config]`
/// writes from the struct, each key its field's name: the struct is the env
/// contract of a feature, and no field is reachable from code alone. A config
/// whose fields depend on each other writes it by hand, under
/// `#[config(from_env = "manual")]`, as a generic one does, whose bounds the derive
/// does not write.
///
/// # The deployment can always override, per field
///
/// A config pinned in code (`HttpModule::for_root(cfg)`) is the **base**, not
/// the answer: [`resolve`](Self::resolve) still runs `from_env` over it, per
/// **field**, reading the real process environment alone:
///
/// ```text
/// real env  >  pinned in code  >  .env cascade  >  Default
/// ```
///
/// A pin cuts its whole namespace off the `.env` cascade, the fields
/// `..Default::default()` filled included: a committed file never undoes what
/// the code chose, and each key a cascade file sets there is reported at boot,
/// by name and the import that pinned it
/// (`SHADOWED_CONFIG_VARIABLE`).
///
/// The one hard pin is seeding the value on the builder
/// (`App::builder().provide(cfg)`), for hermetic tests. A seed pins the value,
/// never the checks: it passes every bound and `validate()` before anything
/// reads it. It replaces the load a `for_root` queues too, so the base pinned
/// there is never read. A named instance's config is seeded as
/// [`Instanced<Marker, C>`](nest_rs_core::Instanced), the type its module holds
/// it under and [`read_for`] answers; a bare `C` seeds the default instance alone.
///
/// # What the container holds
///
/// The container holds a config once loaded, which [`ProviderResidency`] states:
/// `#[config]` writes it, and an `impl Config` on a struct it does not decorate
/// comes with its own, `const SINGLETON: bool = true`. So a host injects its config
/// (`#[inject] config: Arc<C>`), and is refused holding it by value.
pub trait Config:
    Namespaced + Validate + ProviderResidency + Clone + Default + Send + Sync + Sized + 'static
{
    /// Field-by-field overlay of this namespace's environment over `base`: every
    /// field takes its `<PREFIX>_<NAMESPACE>__<KEY>` value when the variable is
    /// set, and the matching field of `base` when it is not. `#[config]` writes
    /// it, unless the struct says `from_env = "manual"`.
    ///
    /// A set-but-unparseable variable returns `Err` (naming it) and aborts
    /// boot — never a silent fallback.
    ///
    /// The overlay alone: a load reaches it through [`read`] or [`read_for`],
    /// which run the refusals that come before it.
    fn from_env(env: &ConfigService, base: Self) -> Result<Self>;

    /// The fields [`from_env`](Self::from_env) reads whole from one variable —
    /// each `#[config(json)]` field — so a validation failure inside one names
    /// that variable. `#[config]` writes it. Not API: may change in any
    /// release.
    #[doc(hidden)]
    const __WHOLE_FIELDS: &'static [&'static str] = &[];

    /// Resolve this config for the boot: the environment overlaid on `pinned`
    /// when the call site supplied one, on `Default` otherwise, then validated.
    /// A pinned base is outranked by the deployment tier alone, an unpinned one
    /// by the `.env` cascade too.
    ///
    /// The boot resolves the default instance through it; a named instance
    /// takes the same steps under its own namespace, so an override reaches
    /// the default instance alone.
    fn resolve(pinned: Option<Self>) -> Result<Self> {
        resolve_under(Cow::Borrowed(Self::NAMESPACE), pinned)
    }

    /// Read from the environment for this type's namespace with nothing pinned,
    /// and validate the result.
    fn load() -> Result<Self> {
        Self::resolve(None)
    }

    /// The checks [`resolve`](Self::resolve) runs, on a value nobody read from
    /// the environment: every bound over the value itself, then `validate()`.
    /// What a seeded value goes through, before anything reads it.
    ///
    /// ```
    /// # use nest_rs_config::{Bound, Config, CountBounds, config};
    /// const WORKERS: CountBounds = CountBounds::new(
    ///     Bound::new(1, "no worker fires nothing"),
    ///     Bound::new(64, "a controller drives no more"),
    /// );
    ///
    /// #[config(namespace = "kiln")]
    /// #[derive(Clone, Debug)]
    /// pub struct KilnConfig {
    ///     #[config(bounds = WORKERS)]
    ///     pub workers: u32,
    ///     #[validate(length(min = 1))]
    ///     pub label: String,
    /// }
    /// # impl Default for KilnConfig {
    /// #     fn default() -> Self { Self { workers: 4, label: "east".into() } }
    /// # }
    /// assert!(KilnConfig::default().check().is_ok());
    /// assert!(KilnConfig { workers: 0, ..KilnConfig::default() }.check().is_err());
    /// assert!(KilnConfig { label: String::new(), ..KilnConfig::default() }.check().is_err());
    /// ```
    fn check(&self) -> Result<()> {
        check_under(Self::NAMESPACE, self)
    }
}

#[cfg(test)]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
mod tests {
    use super::*;
    use crate::ConfigError;
    use crate::service::var_name;

    // Hand-written impl: the macro emits ::nest_rs_config::Config which a crate
    // cannot resolve against itself. End-to-end wiring is covered in nest-rs-testing.
    #[derive(Clone, Validate, PartialEq, Debug)]
    struct DbCfg {
        url: String,
        #[validate(range(min = 1))]
        max_connections: u32,
    }
    impl Default for DbCfg {
        fn default() -> Self {
            Self {
                url: String::new(),
                max_connections: 10,
            }
        }
    }
    impl ProviderResidency for DbCfg {
        const SINGLETON: bool = true;
    }
    impl Namespaced for DbCfg {
        const NAMESPACE: &'static str = "testdb";
    }
    impl Config for DbCfg {
        fn from_env(env: &ConfigService, base: Self) -> Result<Self> {
            Ok(Self {
                url: env.get("URL")?.unwrap_or(base.url),
                max_connections: env
                    .parse("MAX_CONNECTIONS")?
                    .unwrap_or(base.max_connections),
            })
        }
    }

    #[test]
    fn load_maps_each_field_from_its_variable() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(var_name("testdb", "URL"), "postgres://localhost/app");
            jail.set_env(var_name("testdb", "MAX_CONNECTIONS"), "5");
            let cfg = DbCfg::load().expect("config loads from its namespace");
            assert_eq!(
                cfg,
                DbCfg {
                    url: "postgres://localhost/app".into(),
                    max_connections: 5,
                }
            );
            Ok(())
        });
    }

    #[test]
    fn load_falls_back_to_defaults_when_unset() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(var_name("testdb", "URL"), "postgres://localhost/app");
            let cfg = DbCfg::load().expect("config loads with defaults");
            assert_eq!(cfg.max_connections, 10);
            Ok(())
        });
    }

    /// One namespace per test: `load_cascade`'s set-if-absent write and the
    /// `PUBLISHED` set are process-global.
    macro_rules! port_config {
        ($ty:ident, $ns:literal) => {
            #[derive(Clone, Validate)]
            struct $ty {
                port: u16,
            }
            impl Default for $ty {
                fn default() -> Self {
                    Self { port: 3000 }
                }
            }
            impl ProviderResidency for $ty {
                const SINGLETON: bool = true;
            }
            impl Namespaced for $ty {
                const NAMESPACE: &'static str = $ns;
            }
            impl Config for $ty {
                fn from_env(env: &ConfigService, base: Self) -> Result<Self> {
                    Ok(Self {
                        port: env.parse("PORT")?.unwrap_or(base.port),
                    })
                }
            }
        };
    }

    port_config!(PinnedVsFileCfg, "pinfile");
    port_config!(PinnedVsDeployCfg, "pindeploy");

    /// A committed `.env` loses to a pin, asserted through the public `resolve`.
    #[test]
    fn a_committed_dotenv_file_loses_to_a_for_root_pin() {
        figment::Jail::expect_with(|jail| {
            // Built, not spelled: a literal name under a renamed prefix would
            // pass this test for the wrong reason.
            jail.create_file(".env", &format!("{}=3555", var_name("pinfile", "PORT")))?;
            crate::dotenv::load_cascade(std::path::Path::new("."), crate::Environment::Development);

            assert_eq!(
                PinnedVsFileCfg::load().expect("loads unpinned").port,
                3555,
                "with nothing pinned the cascade still outranks the in-code default",
            );
            assert_eq!(
                PinnedVsFileCfg::resolve(Some(PinnedVsFileCfg { port: 8080 }))
                    .expect("loads pinned")
                    .port,
                8080,
                "a `.env` committed beside the code must not silently undo a `for_root` pin",
            );
            Ok(())
        });
    }

    #[test]
    fn a_real_deployment_variable_outranks_a_for_root_pin() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(var_name("pindeploy", "PORT"), "3555");

            assert_eq!(
                PinnedVsDeployCfg::resolve(Some(PinnedVsDeployCfg { port: 8080 }))
                    .expect("loads pinned")
                    .port,
                3555,
                "the deployment is the last word — it is the tier the code cannot see",
            );
            Ok(())
        });
    }

    #[test]
    fn load_validates_on_the_way_in() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(var_name("testdb", "MAX_CONNECTIONS"), "0");
            let err = DbCfg::load().expect_err("max_connections = 0 violates min = 1");
            assert!(matches!(err, ConfigError::Validation { .. }));
            Ok(())
        });
    }

    #[test]
    fn load_fails_loudly_on_an_unparseable_value() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(var_name("testdb", "MAX_CONNECTIONS"), "lots");
            let err = DbCfg::load().expect_err("non-numeric must abort the boot");
            assert!(
                matches!(err, ConfigError::Parse { ref var, .. } if *var == var_name("testdb", "MAX_CONNECTIONS"))
            );
            Ok(())
        });
    }
}
