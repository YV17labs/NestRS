//! Build-time validation of the module import graph (the access contract).
//!
//! A provider's `#[inject]` dependency (and the layers it binds —
//! `#[use_guards]`, `#[use_pipes]`, `#[use_interceptors]`,
//! `#[use_exception_filters]` — and each provider its handlers resolve
//! through a parameter) must be provided by its own
//! module, a module in its transitive import closure, or global infrastructure
//! (seeds + factory outputs); otherwise the boot fails with an
//! [`AccessGraphError`]. Runtime [`Container::get`](crate::Container::get) is
//! an unchecked escape hatch.

use std::any::TypeId;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use crate::Container;
use crate::close::Reads;
use crate::container::ProviderScope;
use crate::error::{
    AccessError, AccessGraphError, MissingDependencyError, ProviderCycleError, ScopeViolationError,
    ScopedLayerError, UnbuiltCause, UngatedDiscoveryError,
};
use crate::host_runtime::runtime_modules;
use crate::layer_chain::__private::PooledProvider;
use crate::remedy::remedy_for;
use crate::type_name::short_static;

pub(crate) use self::__private::{HostLayers, HostRequires, ModuleDescriptor, ProviderDescriptor};

/// How a boot error names a dependency whose provider reported no label.
pub(crate) const UNNAMED_DEPENDENCY: &str = "<unnamed dependency>";

/// `access` is private: its tier-2 items live here, reached only
/// through the crate's `__private`.
pub(crate) mod __private {
    use std::any::TypeId;

    use super::{Composition, ReachableProviders, provider_name};
    use crate::layer_chain::__private::PooledProvider;
    use crate::{Container, InjectedRemedy};

    /// The reachability set of exactly `types`, for a test that builds its
    /// container by hand and seeds the set it means.
    pub fn reachable_providers(types: impl IntoIterator<Item = TypeId>) -> ReachableProviders {
        ReachableProviders(types.into_iter().collect())
    }

    /// The provider a module the app imports lists for `key`, by its own type, and that
    /// module; `None` where a factory or a hand-written module registers the key.
    pub fn listed_as(container: &Container, key: TypeId) -> Option<(&'static str, &'static str)> {
        let composition = container.get::<Composition>()?;
        inventory::iter::<ModuleDescriptor>()
            .filter(|module| composition.imports((module.module)()))
            .find_map(|module| {
                let listed = module.providers.iter().find(|p| (p.provides)() == key)?;
                Some((provider_name(listed), module.name))
            })
    }

    /// One provider declared in a module's `providers = [...]`, recorded by the
    /// `#[module]` macro for the access-graph check.
    pub struct ProviderDescriptor {
        /// The provider type's name, for boot errors.
        pub name: &'static str,
        /// The container key this provider registers under:
        /// `TypeId::of::<Concrete>()` for an `#[injectable]`, or
        /// `TypeId::of::<Arc<dyn Trait>>()` for a `Foo as dyn Trait` binding.
        pub provides: fn() -> TypeId,
        /// The provider's own type, whichever key it registers under — what tells
        /// a decorated host bound as `dyn Trait` from one no module lists.
        pub provider: fn() -> TypeId,
        /// Extra container keys this provider registers on its module's behalf,
        /// each with its label ([`Discoverable::also_provides`](crate::Discoverable::also_provides)).
        pub also_provides: fn() -> Vec<(TypeId, &'static str)>,
        /// `TypeId` of each bare `#[inject]` field plus each attribute-referenced
        /// layer (`#[use_guards]`, `#[use_pipes]`, `#[use_interceptors]`,
        /// `#[use_exception_filters]`).
        pub injects: fn() -> Vec<TypeId>,
        /// Label for each [`injects`](Self::injects) entry, in the same order; may
        /// be shorter than `injects`, never longer.
        pub inject_names: fn() -> Vec<&'static str>,
        /// `TypeId` of each `#[inject] Option<Arc<…>>` field, checked like
        /// [`injects`](Self::injects) but for one no reached module provides,
        /// which is simply absent; a `Net` around the provider
        /// follows it too.
        pub injects_optional: fn() -> Vec<TypeId>,
        /// Label for each [`injects_optional`](Self::injects_optional) entry, in
        /// the same order; may be shorter, never longer.
        pub inject_optional_names: fn() -> Vec<&'static str>,
        /// Each provider a handler resolves through a parameter, with its label
        /// ([`Discoverable::injected_per_request`](crate::Discoverable::injected_per_request)):
        /// checked like [`injects`](Self::injects), never for scope.
        pub injects_per_request: fn() -> Vec<(TypeId, &'static str)>,
        /// The remedy each dependency's type carries, by its key
        /// ([`Discoverable::injected_remedies`](crate::Discoverable::injected_remedies)):
        /// read only where the boot refuses one.
        pub inject_remedies: fn() -> Vec<InjectedRemedy>,
        /// Each layer an app-wide pool's declaration lists; none for any other
        /// provider.
        pub pooled: fn() -> Vec<PooledProvider>,
    }

    /// The layers one provider-hosted dispatch site binds — a `#[process]`
    /// method's, a trigger's, an `#[on_event]` method's — submitted by its
    /// decorator, so the access graph checks them as dependencies of its host,
    /// whose struct a decorator of another concern (`#[injectable]`) declared.
    pub struct HostLayers {
        /// The host provider's type.
        pub host: fn() -> TypeId,
        /// Each layer the site binds, with its label for boot errors.
        pub layers: fn() -> Vec<(TypeId, &'static str)>,
    }

    /// A key one decorator's generated code resolves through the container on
    /// its host's behalf — the unit of work `#[crud]`'s operations run in —
    /// submitted by that decorator, so the access graph checks it as a
    /// dependency of its host, never for scope.
    pub struct HostRequires {
        /// The host provider's type.
        pub host: fn() -> TypeId,
        /// The container key required, with its label for boot errors.
        pub requires: fn() -> (TypeId, &'static str),
    }

    /// Per-module descriptor submitted to the link-time registry by `#[module]`.
    pub struct ModuleDescriptor {
        /// `TypeId` of the `#[module]` struct, matched against other modules'
        /// [`imports`](Self::imports).
        pub module: fn() -> TypeId,
        /// The module type's name, for boot errors.
        pub name: &'static str,
        /// `module_path!()` at the `#[module]` site, whose folder is the module's
        /// ([`ModuleFolders`](super::ModuleFolders)).
        pub origin: &'static str,
        /// Every import in declaration order: a module by its type, a dynamic
        /// import (`for_root(...)`) by the module its value declares
        /// ([`DynamicModule::module`](crate::DynamicModule::module)).
        pub imports: &'static [fn() -> TypeId],
        /// Every provider this module declares in its `providers = [...]`.
        pub providers: &'static [ProviderDescriptor],
    }
}

impl ProviderDescriptor {
    /// What it injects, as it reports it.
    fn injections(&self) -> Vec<Injection> {
        injections(
            &(self.injects)(),
            &(self.inject_names)(),
            &(self.injects_optional)(),
            &(self.inject_optional_names)(),
        )
    }

    /// What building it asks for, a double standing in for each provider of
    /// `doubled`: a pool's declaration asks for what each layer still built injects.
    pub(crate) fn asks_for(&self, doubled: &HashSet<TypeId>) -> Vec<Injection> {
        if doubled.contains(&(self.provider)()) {
            return Vec::new();
        }
        let layers = (self.pooled)();
        if layers.is_empty() {
            return self.injections();
        }
        layers
            .iter()
            .filter(|layer| !doubled.contains(&layer.key()))
            .flat_map(PooledProvider::injections)
            .collect()
    }
}

inventory::collect!(ModuleDescriptor);
inventory::collect!(HostLayers);
inventory::collect!(HostRequires);

/// Every module `module` imports: those its `imports = [...]` names, in order,
/// then what its own decorator brings, then what each of its providers' does.
fn imported_by(module: &ModuleDescriptor) -> impl DoubleEndedIterator<Item = TypeId> {
    let listed = module.providers.iter().map(|provider| provider.provider);
    module.imports.iter().map(|import| import()).chain(
        std::iter::once(module.module)
            .chain(listed)
            .flat_map(|host| runtime_modules(host())),
    )
}

/// What a decorator declares of each host, by host, with the labels: the
/// layers its sites bind, or the keys its generated code requires.
pub(crate) type HostDependencies = HashMap<TypeId, Vec<(TypeId, &'static str)>>;

/// What the binary's link-time registries add to the access graph, read once
/// per boot, with the layers each app-wide pool's declaration lists.
#[derive(Default)]
pub(crate) struct LinkedDeclarations {
    /// Every [`HostLayers`] entry, by host, and each pool's layers, by its
    /// declaration — checked for scope too.
    pub(crate) layers: HostDependencies,
    /// Every [`HostRequires`] entry, by host.
    pub(crate) required: HostDependencies,
    /// What each app-wide pool's declaration injects in truth, by declaration:
    /// the dependencies of the layers it registers itself, each flagged when
    /// optional.
    pub(crate) pools: HashMap<TypeId, Vec<Injection>>,
}

impl LinkedDeclarations {
    /// The entries linked into this binary.
    pub(crate) fn linked() -> Self {
        let mut layers = HostDependencies::new();
        for entry in inventory::iter::<HostLayers>() {
            layers
                .entry((entry.host)())
                .or_default()
                .extend((entry.layers)());
        }
        let mut required = HostDependencies::new();
        for entry in inventory::iter::<HostRequires>() {
            required
                .entry((entry.host)())
                .or_default()
                .push((entry.requires)());
        }
        Self {
            layers,
            required,
            pools: HashMap::new(),
        }
    }

    /// Hold `declaration` to the `layers` its pool lists, as a site's host is
    /// held to the layers it binds — the pool resolves them once, at mount — and
    /// to what those it registers itself inject, which is `injected`.
    pub(crate) fn pool(
        &mut self,
        declaration: TypeId,
        layers: impl Iterator<Item = (TypeId, &'static str)>,
        injected: Vec<Injection>,
    ) {
        self.pools.insert(declaration, injected);
        self.layers.entry(declaration).or_default().extend(layers);
    }

    /// What `provider` injects in truth: a declaration reports what every layer
    /// it lists injects, and answers only for those it registers.
    pub(crate) fn injected_by(&self, provider: &ProviderDescriptor) -> Vec<Injection> {
        self.pools
            .get(&(provider.provider)())
            .cloned()
            .unwrap_or_else(|| provider.injections())
    }
}

/// Provider keys reachable from the running app's module tree — every provider
/// of a reachable module plus the global infrastructure keys — which the boot
/// seals into the container, so every discovery reader gates its inventory.
pub struct ReachableProviders(HashSet<TypeId>);

impl ReachableProviders {
    /// The set of `keys`, as the boot seals it.
    pub(crate) fn new(keys: HashSet<TypeId>) -> Self {
        Self(keys)
    }

    /// The set the running app's boot sealed into `container`, or a refusal
    /// naming `reader` — what the caller discovers, as its inert-host report
    /// names it: discovery never runs ungated.
    ///
    /// ```
    /// use nest_rs_core::{Container, ReachableProviders};
    ///
    /// let by_hand = Container::builder().build()?;
    /// let refused = ReachableProviders::of(&by_hand, "#[process] method").err();
    /// assert_eq!(refused.map(|refused| refused.reader), Some("#[process] method"));
    /// # Ok::<(), nest_rs_core::ContainerError>(())
    /// ```
    pub fn of(
        container: &Container,
        reader: &'static str,
    ) -> Result<Arc<Self>, UngatedDiscoveryError> {
        container
            .get::<Self>()
            .ok_or(UngatedDiscoveryError { reader })
    }

    /// Whether `provider` belongs to a module the app imports, or is global
    /// infrastructure — the gate a reader applies before it mounts an entry.
    pub fn reaches(&self, provider: TypeId) -> bool {
        self.0.contains(&provider)
    }
}

/// The folder each linked module stands in: the gate of what belongs to a module by
/// where it is written, as an entity does, no module listing it. [`ReachableProviders`]
/// is the gate of what one lists.
pub struct ModuleFolders(Vec<(&'static str, bool)>);

impl ModuleFolders {
    /// The folder of each of `descriptors`, and whether it is one of `reached`.
    pub(crate) fn from_descriptors(
        descriptors: &[&ModuleDescriptor],
        reached: &[&ModuleDescriptor],
    ) -> Self {
        let reached: HashSet<TypeId> = reached.iter().map(|d| (d.module)()).collect();
        let folders = descriptors.iter().map(|d| {
            let folder = d.origin.strip_suffix("::module").unwrap_or(d.origin);
            (folder, reached.contains(&(d.module)()))
        });
        Self(folders.collect())
    }

    /// The folders the running app's boot provided to `container`, or a refusal naming
    /// `reader`, as [`ReachableProviders::of`] says it.
    pub fn of(
        container: &Container,
        reader: &'static str,
    ) -> Result<Arc<Self>, UngatedDiscoveryError> {
        let folders = container.get::<Self>();
        folders.ok_or(UngatedDiscoveryError { reader })
    }

    /// Whether the app imports the module `origin`, a `module_path!()`, belongs to: the one
    /// of the innermost folder holding it. `None` where no module's folder does.
    pub fn imports(&self, origin: &str) -> Option<bool> {
        let holds = |folder: &str| {
            let below = origin.strip_prefix(folder);
            below.is_some_and(|below| below.is_empty() || below.starts_with("::"))
        };
        let holding = self.0.iter().filter(|(folder, _)| holds(folder));
        let innermost = holding.max_by_key(|(folder, imported)| (folder.len(), *imported));
        innermost.map(|(_, imported)| *imported)
    }
}

/// What a discovery site reads to say why a host it found is inert: the crates
/// the app's roots are written in, and the modules those roots reach
/// ([`inert_host`](crate::inert_host)).
pub struct Composition {
    root_crates: Vec<&'static str>,
    roots: Vec<TypeId>,
    modules: HashSet<TypeId>,
    overridden: HashSet<TypeId>,
    imported: HashSet<TypeId>,
    read: HashSet<TypeId>,
}

impl Composition {
    /// The composition of an app built from `roots`, each with its type's
    /// name, in which a test's overrides stand in for the providers
    /// `overridden`, and whose register phase ran the modules `imported`.
    pub(crate) fn from_descriptors(
        descriptors: &[&ModuleDescriptor],
        roots: &[(TypeId, &'static str)],
        overridden: HashSet<TypeId>,
        imported: HashSet<TypeId>,
    ) -> Self {
        let by_id: HashMap<TypeId, &ModuleDescriptor> =
            descriptors.iter().map(|d| ((d.module)(), *d)).collect();
        let ids: Vec<TypeId> = roots.iter().map(|(id, _)| *id).collect();
        let mut root_crates: Vec<&'static str> =
            roots.iter().map(|(_, name)| crate_of(name)).collect();
        root_crates.sort_unstable();
        root_crates.dedup();
        Self {
            root_crates,
            modules: reachable(&ids, &by_id),
            roots: ids,
            overridden,
            imported,
            read: HashSet::new(),
        }
    }

    /// The same, of an app whose factories and listed providers say they read `keys`.
    pub(crate) fn reading(mut self, keys: impl IntoIterator<Item = TypeId>) -> Self {
        self.read.extend(keys);
        self
    }

    /// Whether a factory or a listed provider of this app says it reads `key`.
    pub fn reads(&self, key: TypeId) -> bool {
        self.read.contains(&key)
    }

    /// Whether `origin` — a `module_path!()` — is in a crate the app's roots
    /// are written in.
    pub fn is_the_apps_own(&self, origin: &str) -> bool {
        self.root_crates.contains(&crate_of(origin))
    }

    /// Whether the app reaches the module `module`.
    pub fn reaches(&self, module: TypeId) -> bool {
        self.modules.contains(&module)
    }

    /// Whether any import of this boot ran the module `module`, a hand-written
    /// module's included, which [`reaches`](Self::reaches), the gate discovery
    /// reads, does not follow.
    pub(crate) fn imports(&self, module: TypeId) -> bool {
        self.imported.contains(&module)
    }

    /// Whether the app boots the module `module`: one of its roots.
    pub(crate) fn is_root(&self, module: TypeId) -> bool {
        self.roots.contains(&module)
    }

    /// Whether a test's override stands in for the provider `provider`, which
    /// the app then never built.
    pub(crate) fn overrides(&self, provider: TypeId) -> bool {
        self.overridden.contains(&provider)
    }
}

/// The crate a `module_path!()` or a `type_name` is rooted in.
fn crate_of(path: &str) -> &str {
    path.split("::").next().unwrap_or(path)
}

/// The reachable providers **in declaration order** — modules depth-first from
/// the root along what each imports, each module's `providers = [...]` left to
/// right — for the event bus's listener order, which link order cannot give.
pub struct ProviderOrder {
    declared: HashMap<TypeId, usize>,
    imports_first: HashMap<TypeId, usize>,
}

impl ProviderOrder {
    /// Index each provider by its position in `order`.
    pub fn new(order: impl IntoIterator<Item = TypeId>) -> Self {
        Self {
            declared: positions(order),
            imports_first: HashMap::new(),
        }
    }

    /// The same, `order` being that of [`rank_imports_first`](Self::rank_imports_first).
    pub(crate) fn imports_first(self, order: impl IntoIterator<Item = TypeId>) -> Self {
        Self {
            imports_first: positions(order),
            ..self
        }
    }

    /// Rank of `provider` in declaration order; unreachable providers sort last.
    pub fn rank(&self, provider: TypeId) -> usize {
        self.declared.get(&provider).copied().unwrap_or(usize::MAX)
    }

    /// The same where a module's own come after those of each module it imports: the order modules
    /// are built in, for what a provider does that another module's relies on.
    pub fn rank_imports_first(&self, provider: TypeId) -> usize {
        let rank = self.imports_first.get(&provider);
        rank.copied().unwrap_or(usize::MAX)
    }
}

/// Each type of `order` by its position in it.
pub(crate) fn positions(order: impl IntoIterator<Item = TypeId>) -> HashMap<TypeId, usize> {
    order
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect()
}

/// Validate the access graph: every provider's dependency must be reachable
/// from its module's import closure or be global infrastructure.
///
/// Pure over its inputs, but for what a host's decorator brings and the remedy a
/// crate names for a key no module provides or none in reach does. `roots`
/// without a descriptor terminate a branch, making a hand-written root a no-op. A
/// provider in `overridden` is never built, so what it injects is not checked;
/// `linked` holds what each host's decorators declare of it.
pub(crate) fn validate_access_graph(
    descriptors: &[&ModuleDescriptor],
    roots: &[TypeId],
    global: &HashSet<TypeId>,
    registered: &HashSet<TypeId>,
    scoped_or_transient: &HashSet<TypeId>,
    overridden: &HashSet<TypeId>,
    linked: &LinkedDeclarations,
) -> Result<(), AccessError> {
    let by_id: HashMap<TypeId, &ModuleDescriptor> =
        descriptors.iter().map(|d| ((d.module)(), *d)).collect();

    // In source order, so the same app is refused the same way on every boot.
    let walked = reachable_in_order(roots, &by_id);
    let reached: HashSet<TypeId> = walked.iter().copied().collect();
    // An optional dependency's owner is read among the modules this app reaches:
    // one only another binary's module provides is absent here, not a leak. So is
    // a key a hand-written module registers: that module, not the other binary's.
    let provided_by = owners(descriptors.iter().copied());
    let in_reach = || {
        descriptors
            .iter()
            .copied()
            .filter(|d| reached.contains(&(d.module)()))
    };
    let reached_provided_by = owners(in_reach());
    // Importing one is the fix whatever the key's crate names: that crate's
    // binding beside it would register the key twice.
    let reached_listings = listings(in_reach());

    for module_id in &walked {
        let Some(desc) = by_id.get(module_id) else {
            continue;
        };

        let mut closure_keys = HashSet::new();
        for import_id in reachable(&[*module_id], &by_id) {
            if let Some(imported) = by_id.get(&import_id) {
                closure_keys.extend(imported.providers.iter().flat_map(provided_keys));
            }
        }

        for p in desc
            .providers
            .iter()
            .filter(|p| !overridden.contains(&(p.provider)()))
        {
            let host = (p.provider)();
            let bound_layers = linked.layers.get(&host).into_iter().flatten().copied();
            // A site, or an app-wide pool, resolves its layers once, at boot: a
            // request-scoped one would refuse there naming a missing import, a
            // transient one be shared by every run.
            if let Some((_, layer)) = bound_layers
                .clone()
                .find(|(layer, _)| scoped_or_transient.contains(layer))
            {
                return Err(ScopedLayerError {
                    module: desc.name,
                    host: provider_name(p),
                    layer,
                }
                .into());
            }
            let deps = linked.injected_by(p);
            // Without this, the register phase (which gates readiness on the
            // singleton map) silently drops a singleton holding a scoped or
            // transient dependency, and everything downstream of it — or, held
            // optionally, builds it with `None` forever.
            let consumer_is_scoped = scoped_or_transient.contains(&(p.provides)());
            if !consumer_is_scoped
                && let Some((_, dependency, _)) = deps
                    .iter()
                    .find(|(dep, _, _)| scoped_or_transient.contains(dep))
            {
                return Err(ScopeViolationError {
                    module: desc.name,
                    consumer: p.name,
                    dependency,
                }
                .into());
            }
            let host_requires = linked.required.get(&host).into_iter().flatten().copied();
            // A request-scoped provider is what a handler's parameter is for,
            // so it is out of the scope check above.
            let per_request = (p.injects_per_request)()
                .into_iter()
                .chain(bound_layers)
                .chain(host_requires)
                .map(|(dep, name)| (dep, name, false));
            for (dep, name, optional) in deps.into_iter().chain(per_request) {
                if global.contains(&dep) || closure_keys.contains(&dep) {
                    continue;
                }
                let owners = if optional || registered.contains(&dep) {
                    &reached_provided_by
                } else {
                    &provided_by
                };
                let owner = reached_listings
                    .get(&dep)
                    .map(|listing| (listing, None))
                    .or_else(|| {
                        owners
                            .get(&dep)
                            .map(|owner| (owner, remedy_for(dep, p.inject_remedies)))
                    });
                if let Some((&(dependency, owner), remedy)) = owner {
                    return Err(AccessGraphError {
                        module: desc.name,
                        consumer: p.name,
                        dependency,
                        owner,
                        remedy,
                    }
                    .into());
                }
                // A hand-written `impl Module` registers imperatively, invisible
                // to this graph; an optional nothing reached provides is absent.
                if optional || registered.contains(&dep) {
                    continue;
                }
                return Err(MissingDependencyError {
                    module: desc.name,
                    consumer: p.name,
                    dependency: name,
                    remedy: remedy_for(dep, p.inject_remedies),
                }
                .into());
            }
        }
    }
    Ok(())
}

/// The provider and the module of each key `modules` declare. First listing
/// wins: it only names a module to import, and two imported modules
/// registering one key already failed the boot (`DuplicateProviderError`). A
/// listing under the key's own type goes before what a provider registers on
/// its module's behalf: a pool reports a layer a module may well list.
fn owners<'a>(
    modules: impl Iterator<Item = &'a ModuleDescriptor> + Clone,
) -> HashMap<TypeId, (&'static str, &'static str)> {
    let mut owners = listings(modules.clone());
    for d in modules {
        for p in d.providers {
            for (key, label) in (p.also_provides)() {
                owners.entry(key).or_insert((label, d.name));
            }
        }
    }
    owners
}

/// The provider and the module of each key `modules` list under the key's own
/// type, first listing first.
fn listings<'a>(
    modules: impl Iterator<Item = &'a ModuleDescriptor>,
) -> HashMap<TypeId, (&'static str, &'static str)> {
    let mut listings = HashMap::new();
    for d in modules {
        for p in d.providers {
            listings.entry((p.provides)()).or_insert((p.name, d.name));
        }
    }
    listings
}

/// `ids` beside their labels, in order, a missing label read as unnamed.
pub(crate) fn labelled<'a>(
    ids: &'a [TypeId],
    names: &'a [&'static str],
) -> impl Iterator<Item = (TypeId, &'static str)> + 'a {
    ids.iter().enumerate().map(|(i, id)| {
        let name = names.get(i).copied().unwrap_or(UNNAMED_DEPENDENCY);
        (*id, name)
    })
}

/// One dependency a provider injects: its key, its label, whether it is
/// optional.
pub(crate) type Injection = (TypeId, &'static str, bool);

/// `required`, then `optional`, each beside its label and flagged.
pub(crate) fn injections(
    required: &[TypeId],
    required_names: &[&'static str],
    optional: &[TypeId],
    optional_names: &[&'static str],
) -> Vec<Injection> {
    labelled(required, required_names)
        .map(|(dep, name)| (dep, name, false))
        .chain(labelled(optional, optional_names).map(|(dep, name)| (dep, name, true)))
        .collect()
}

/// The first cycle among the request-scoped and transient providers the roots
/// reach — each in `scopes` — in the order each waits on the next, through
/// what it injects, optionally or not: both resolve through the request's
/// scope when it is built. Walked depth-first in declaration order, so the
/// same app names the same chain. A factory registered by hand has no
/// descriptor, and its cycle is left to the panic at first resolution.
pub(crate) fn scoped_cycle(
    descriptors: &[&ModuleDescriptor],
    roots: &[TypeId],
    scopes: &HashMap<TypeId, ProviderScope>,
    overridden: &HashSet<TypeId>,
) -> Option<ProviderCycleError> {
    let graph = ProviderGraph::new(descriptors, roots, overridden, &[], |p| {
        scopes.contains_key(&(p.provides)())
    });
    let cycle = graph.first_cycle(0..graph.nodes.len())?;
    let scope = scopes[&(graph.nodes[cycle[0]].1.provides)()];
    graph.cycle_error(&cycle, scope)
}

/// The first cycle among the singletons the roots reach that one of `waiting`
/// — a provider by a key it registers — waits on, at any depth, through what
/// each injects, optionally or not. Singletons of one module are ordered, and
/// a cycle among them refused, by the register phase; across modules importing
/// each other, one module registers before the other's providers exist, so
/// the cycle shows only as a provider never built or built without an
/// optional dependency, from which the walk starts. One through a factory of `reads`
/// leaves neither: it is walked from the factory.
pub(crate) fn singleton_cycle(
    descriptors: &[&ModuleDescriptor],
    roots: &[TypeId],
    scopes: &HashMap<TypeId, ProviderScope>,
    waiting: &[TypeId],
    injecting_nothing: &HashSet<TypeId>,
    reads: &[Reads],
) -> Option<ProviderCycleError> {
    let ran: Vec<_> = reads.iter().filter(|it| it.factory.is_some()).collect();
    let graph = ProviderGraph::new(descriptors, roots, injecting_nothing, &ran, |p| {
        !scopes.contains_key(&(p.provides)())
    });
    let starts = waiting
        .iter()
        .filter_map(|key| graph.node_of.get(key).copied())
        .chain(graph.nodes.len()..graph.edges.len());
    let cycle = graph.first_cycle(starts)?;
    graph.cycle_error(&cycle, ProviderScope::Singleton)
}

/// The providers the roots reach that a filter keeps, one node per provider
/// type with its module, in declaration order, and an edge from each to the
/// node registering what it injects, optionally or not — none from a provider
/// [`injecting_nothing`](crate::ContainerBuilder::injecting_nothing). The factories that
/// ran follow the last node, each with an edge to what it declared it reads.
struct ProviderGraph<'a> {
    nodes: Vec<(&'a ModuleDescriptor, &'a ProviderDescriptor)>,
    factories: Vec<&'static str>,
    node_of: HashMap<TypeId, usize>,
    edges: Vec<Vec<usize>>,
}

impl<'a> ProviderGraph<'a> {
    fn new(
        descriptors: &[&'a ModuleDescriptor],
        roots: &[TypeId],
        injecting_nothing: &HashSet<TypeId>,
        ran: &[&Reads],
        keep: impl Fn(&ProviderDescriptor) -> bool,
    ) -> Self {
        let by_id: HashMap<TypeId, &ModuleDescriptor> =
            descriptors.iter().map(|d| ((d.module)(), *d)).collect();
        let mut nodes: Vec<(&ModuleDescriptor, &ProviderDescriptor)> = Vec::new();
        let mut node_of = HashMap::new();
        let mut node_of_provider: HashMap<TypeId, usize> = HashMap::new();
        for module in reachable_in_order(roots, &by_id)
            .iter()
            .filter_map(|id| by_id.get(id))
        {
            for p in module.providers.iter().filter(|p| keep(p)) {
                // `Foo as dyn A, Foo as dyn B` is two descriptors of one provider.
                let node = *node_of_provider.entry((p.provider)()).or_insert_with(|| {
                    nodes.push((*module, p));
                    nodes.len() - 1
                });
                // A listing under the key's own type goes before what a
                // provider registers on its module's behalf: a pool reports a
                // layer a module may well list.
                node_of.insert((p.provides)(), node);
                node_of.insert((p.provider)(), node);
                for (key, _) in (p.also_provides)() {
                    node_of.entry(key).or_insert(node);
                }
            }
        }
        for (i, factory) in ran.iter().enumerate() {
            for key in &factory.provides {
                node_of.entry(*key).or_insert(nodes.len() + i);
            }
        }
        let edges = nodes
            .iter()
            .map(|(_, p)| {
                if injecting_nothing.contains(&(p.provider)()) {
                    return Vec::new();
                }
                (p.injects)()
                    .into_iter()
                    .chain((p.injects_optional)())
                    .filter_map(|key| node_of.get(&key).copied())
                    .collect()
            })
            .chain(ran.iter().map(|factory| {
                let inputs = factory.inputs.iter();
                inputs.filter_map(|key| node_of.get(key).copied()).collect()
            }))
            .collect();
        Self {
            factories: ran.iter().filter_map(|it| it.factory).collect(),
            nodes,
            node_of,
            edges,
        }
    }

    /// The first cycle a walk from each of `starts`, in turn, closes.
    fn first_cycle(&self, mut starts: impl Iterator<Item = usize>) -> Option<Vec<usize>> {
        let mut done = vec![false; self.edges.len()];
        starts.find_map(|start| cycle_from(start, &self.edges, &mut done))
    }

    /// `cycle` refused, named by its first listed provider's module; `None` among factories
    /// alone, which [`FactoryCycleError`](crate::FactoryCycleError) refuses.
    fn cycle_error(&self, cycle: &[usize], scope: ProviderScope) -> Option<ProviderCycleError> {
        let listed = |i: &usize| self.nodes.get(*i);
        let name = |i: &usize| match listed(i) {
            Some((_, provider)) => provider_name(provider),
            None => short_static(self.factories[*i - self.nodes.len()]),
        };
        Some(ProviderCycleError {
            module: cycle.iter().find_map(listed)?.0.name,
            scope,
            chain: cycle.iter().map(name).collect(),
        })
    }
}

/// A provider by its own type, as its module lists it — `Foo` for a `Foo as
/// dyn Trait` binding, whose descriptor is named for the trait.
fn provider_name(provider: &ProviderDescriptor) -> &'static str {
    let own = (provider.provider)();
    if (provider.provides)() == own {
        return provider.name;
    }
    (provider.also_provides)()
        .into_iter()
        .find(|(key, _)| *key == own)
        .map_or(provider.name, |(_, label)| label)
}

/// The first cycle a depth-first walk from `start` closes, as the nodes from
/// the one it returns to, that one repeated last; `done` marks the nodes no
/// cycle passes through, across calls.
pub(crate) fn cycle_from(
    start: usize,
    edges: &[Vec<usize>],
    done: &mut [bool],
) -> Option<Vec<usize>> {
    if done[start] {
        return None;
    }
    let mut path = vec![start];
    let mut next_edge = vec![0usize];
    while let Some(&at) = path.last() {
        let edge = next_edge.last_mut()?;
        let Some(&to) = edges[at].get(*edge) else {
            done[at] = true;
            path.pop();
            next_edge.pop();
            continue;
        };
        *edge += 1;
        if let Some(on_path) = path.iter().position(|seen| *seen == to) {
            let mut cycle = path[on_path..].to_vec();
            cycle.push(to);
            return Some(cycle);
        }
        if !done[to] {
            path.push(to);
            next_edge.push(0);
        }
    }
    None
}

/// Why `missing`, absent when the module `stalled` built its providers, was
/// absent then though the same boot registered it: a module providing one of
/// them reaches `stalled` through its imports — an import cycle, which
/// `#[module]` breaks by registering one module before the other's providers
/// exist — or, failing that, a registration made later in the boot.
pub(crate) fn unbuilt_cause(
    reached: &[&ModuleDescriptor],
    stalled: TypeId,
    missing: &[TypeId],
) -> UnbuiltCause {
    let by_id: HashMap<TypeId, &ModuleDescriptor> =
        reached.iter().map(|d| ((d.module)(), *d)).collect();
    for key in missing {
        let owners = reached.iter().filter(|d| {
            d.providers
                .iter()
                .flat_map(provided_keys)
                .any(|k| k == *key)
        });
        for owner in owners {
            let owner_id = (owner.module)();
            if owner_id == stalled {
                continue;
            }
            let (Some(there), Some(back)) = (
                import_path(stalled, owner_id, &by_id),
                import_path(owner_id, stalled, &by_id),
            ) else {
                continue;
            };
            // Both paths are shortest, yet may cross one module twice.
            let mut seen = HashSet::new();
            let modules = there
                .iter()
                .chain(&back[1..back.len() - 1])
                .filter(|id| seen.insert(**id))
                .filter_map(|id| by_id.get(id).map(|d| d.name))
                .collect();
            return UnbuiltCause::ImportCycle(modules);
        }
    }
    UnbuiltCause::RegisteredLater(Vec::new())
}

/// Every key `provider` registers: its own, then each it registers on its
/// module's behalf.
fn provided_keys(provider: &ProviderDescriptor) -> impl Iterator<Item = TypeId> {
    std::iter::once((provider.provides)())
        .chain((provider.also_provides)().into_iter().map(|(key, _)| key))
}

/// The shortest import path from `from` to `to`, both included, along
/// [`imported_by`].
fn import_path(
    from: TypeId,
    to: TypeId,
    by_id: &HashMap<TypeId, &ModuleDescriptor>,
) -> Option<Vec<TypeId>> {
    let mut came_from: HashMap<TypeId, TypeId> = HashMap::new();
    let mut queue = std::collections::VecDeque::from([from]);
    while let Some(id) = queue.pop_front() {
        if id == to {
            let mut path = vec![to];
            let mut at = to;
            while let Some(previous) = came_from.get(&at) {
                path.push(*previous);
                at = *previous;
            }
            path.reverse();
            return Some(path);
        }
        let Some(desc) = by_id.get(&id) else {
            continue;
        };
        for import in imported_by(desc) {
            if import != from && !came_from.contains_key(&import) {
                came_from.insert(import, id);
                queue.push_back(import);
            }
        }
    }
    None
}

/// Every module `TypeId` `roots` reach through [`imported_by`] (roots included).
/// A `TypeId` without a descriptor terminates its branch.
fn reachable(roots: &[TypeId], by_id: &HashMap<TypeId, &ModuleDescriptor>) -> HashSet<TypeId> {
    reachable_in_order(roots, by_id).into_iter().collect()
}

/// The same walk, **in source order**: roots first, then what each module
/// imports in [`imported_by`]'s order, depth-first, first occurrence winning.
fn reachable_in_order(roots: &[TypeId], by_id: &HashMap<TypeId, &ModuleDescriptor>) -> Vec<TypeId> {
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut stack: Vec<TypeId> = roots.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        order.push(id);
        if let Some(desc) = by_id.get(&id) {
            stack.extend(imported_by(desc).rev());
        }
    }
    order
}

/// Provider keys the roots reach — `order`, from [`provider_order`] — plus
/// `global`, seeded as [`ReachableProviders`].
pub(crate) fn reachable_provider_ids(
    order: &[TypeId],
    global: &HashSet<TypeId>,
) -> HashSet<TypeId> {
    let mut keys = global.clone();
    keys.extend(order.iter().copied());
    keys
}

/// Every reachable provider in **declaration order**: modules depth-first from
/// the roots along what each imports, and within each module its
/// `providers = [...]` left to right; first occurrence wins. A `Foo as dyn
/// Trait` binding is ranked under both keys it holds, the trait object first.
/// What a provider registers on its module's behalf follows them all — a layer
/// only a pool lists hosts what discovery reads like any provider.
pub(crate) fn provider_order(descriptors: &[&ModuleDescriptor], roots: &[TypeId]) -> Vec<TypeId> {
    providers_along(descriptors, |by_id| reachable_in_order(roots, by_id))
}

/// The same, a module's own providers after those of each module it imports.
pub(crate) fn provider_order_imports_first(
    descriptors: &[&ModuleDescriptor],
    roots: &[TypeId],
) -> Vec<TypeId> {
    providers_along(descriptors, |by_id| modules_imports_first(roots, by_id))
}

fn providers_along(
    descriptors: &[&ModuleDescriptor],
    walk: impl FnOnce(&HashMap<TypeId, &ModuleDescriptor>) -> Vec<TypeId>,
) -> Vec<TypeId> {
    let by_id: HashMap<TypeId, &ModuleDescriptor> =
        descriptors.iter().map(|d| ((d.module)(), *d)).collect();
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut on_their_modules_behalf = Vec::new();
    for module_id in walk(&by_id) {
        let Some(desc) = by_id.get(&module_id) else {
            continue;
        };
        for p in desc.providers {
            for key in [(p.provides)(), (p.provider)()] {
                if seen.insert(key) {
                    order.push(key);
                }
            }
            on_their_modules_behalf.extend((p.also_provides)().into_iter().map(|(key, _)| key));
        }
    }
    order.extend(
        on_their_modules_behalf
            .into_iter()
            .filter(|key| seen.insert(*key)),
    );
    order
}

/// Every reachable provider by its own type, **dependencies first**: each
/// after every provider it injects, optionally or not, at any depth. Providers
/// the graph does not order follow the composition — imported modules before
/// their importer, imports as declared, then each module's `providers = [...]`
/// left to right — and the earliest of them always goes next. A provider in
/// `injecting_nothing` waits on none.
pub(crate) fn dependency_order(
    descriptors: &[&ModuleDescriptor],
    roots: &[TypeId],
    injecting_nothing: &HashSet<TypeId>,
) -> Vec<TypeId> {
    let graph = ProviderGraph::new(descriptors, roots, injecting_nothing, &[], |_| true);
    let by_id: HashMap<TypeId, &ModuleDescriptor> =
        descriptors.iter().map(|d| ((d.module)(), *d)).collect();
    let module_rank = positions(modules_imports_first(roots, &by_id));
    let tie: Vec<(usize, usize)> = graph
        .nodes
        .iter()
        .map(|(module, p)| {
            let at = module_rank.get(&(module.module)()).copied();
            let listed = module.providers.iter().position(|q| std::ptr::eq(q, *p));
            (at.unwrap_or(usize::MAX), listed.unwrap_or_default())
        })
        .collect();

    let nodes = graph.nodes.len();
    let mut waits_on = vec![0usize; nodes];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); nodes];
    for (node, mut deps) in graph.edges.into_iter().enumerate() {
        deps.sort_unstable();
        deps.dedup();
        deps.retain(|dep| *dep != node);
        waits_on[node] = deps.len();
        for dep in deps {
            dependents[dep].push(node);
        }
    }
    let mut ready: BinaryHeap<Reverse<((usize, usize), usize)>> = (0..nodes)
        .filter(|node| waits_on[*node] == 0)
        .map(|node| Reverse((tie[node], node)))
        .collect();
    let mut placed = vec![false; nodes];
    let mut order = Vec::with_capacity(nodes);
    while order.len() < nodes {
        // Only a cycle the seal already refused leaves nothing ready.
        let node = match ready.pop() {
            Some(Reverse((_, node))) => node,
            None => (0..nodes)
                .filter(|node| !placed[*node])
                .min_by_key(|node| tie[*node])
                .unwrap_or_default(),
        };
        placed[node] = true;
        order.push((graph.nodes[node].1.provider)());
        for dependent in &dependents[node] {
            waits_on[*dependent] = waits_on[*dependent].saturating_sub(1);
            if waits_on[*dependent] == 0 && !placed[*dependent] {
                ready.push(Reverse((tie[*dependent], *dependent)));
            }
        }
    }
    order
}

/// The modules `roots` reach, each after every module it imports: imports in
/// [`imported_by`]'s order, depth-first, first occurrence winning.
fn modules_imports_first(
    roots: &[TypeId],
    by_id: &HashMap<TypeId, &ModuleDescriptor>,
) -> Vec<TypeId> {
    fn visit(
        id: TypeId,
        by_id: &HashMap<TypeId, &ModuleDescriptor>,
        seen: &mut HashSet<TypeId>,
        order: &mut Vec<TypeId>,
    ) {
        if !seen.insert(id) {
            return;
        }
        if let Some(desc) = by_id.get(&id) {
            for import in imported_by(desc) {
                visit(import, by_id, seen, order);
            }
        }
        order.push(id);
    }
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    for root in roots {
        visit(*root, by_id, &mut seen, &mut order);
    }
    order
}

/// Every key `root`'s code reaches through `#[inject]`, optional or not, at
/// any depth, `root` included: each provider `descriptors` declare under a key
/// in the set adds what it injects. A key no module declares — a seed, a
/// factory output — ends its branch. The caller passes the modules its app
/// reaches, so another composition's binding is never followed.
pub(crate) fn injection_closure(
    descriptors: &[&ModuleDescriptor],
    root: TypeId,
) -> HashSet<TypeId> {
    let mut reached = HashSet::from([root]);
    let mut stack = vec![root];
    while let Some(key) = stack.pop() {
        let declared = descriptors.iter().flat_map(|d| d.providers);
        for provider in declared.filter(|p| (p.provides)() == key || (p.provider)() == key) {
            for dependency in (provider.injects)()
                .into_iter()
                .chain((provider.injects_optional)())
            {
                if reached.insert(dependency) {
                    stack.push(dependency);
                }
            }
        }
    }
    reached
}

/// The descriptors of the modules `roots` reach along their imports, in no
/// particular order.
pub(crate) fn reachable_descriptors<'a>(
    descriptors: &[&'a ModuleDescriptor],
    roots: &[TypeId],
) -> Vec<&'a ModuleDescriptor> {
    let by_id: HashMap<TypeId, &ModuleDescriptor> =
        descriptors.iter().map(|d| ((d.module)(), *d)).collect();
    let reached = reachable(roots, &by_id);
    descriptors
        .iter()
        .copied()
        .filter(|d| reached.contains(&(d.module)()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::__private::ProviderDescriptor;
    use super::*;

    // Descriptors are hand-built so the global `inventory` registry is untouched.
    struct AppMod;
    struct UsersMod;
    struct BillingMod;

    struct UsersService;
    struct BillingService;
    struct AppGuard;
    struct Db;
    struct OrgsResolver;

    fn no_deps() -> Vec<TypeId> {
        Vec::new()
    }

    fn no_names() -> Vec<&'static str> {
        Vec::new()
    }

    fn billing_names() -> Vec<&'static str> {
        vec!["UsersService"]
    }

    fn no_per_request() -> Vec<(TypeId, &'static str)> {
        Vec::new()
    }

    fn no_remedies() -> Vec<crate::InjectedRemedy> {
        Vec::new()
    }

    fn provides_only_itself() -> Vec<(TypeId, &'static str)> {
        Vec::new()
    }

    fn users_deps() -> Vec<TypeId> {
        vec![TypeId::of::<Db>()]
    }

    fn billing_deps() -> Vec<TypeId> {
        vec![TypeId::of::<UsersService>()]
    }

    fn users_module() -> ModuleDescriptor {
        ModuleDescriptor {
            module: || TypeId::of::<UsersMod>(),
            name: "UsersModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "UsersService",
                provides: || TypeId::of::<UsersService>(),
                provider: || TypeId::of::<UsersService>(),
                injects: users_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        }
    }

    fn global() -> HashSet<TypeId> {
        HashSet::from([TypeId::of::<Db>()])
    }

    #[test]
    fn dependency_on_global_infrastructure_passes() {
        let users = users_module();
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<UsersMod>()],
            providers: &[],
        };
        let descriptors = [&app, &users];
        validate_access_graph(
            &descriptors,
            &[TypeId::of::<AppMod>()],
            &global(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect("a dependency on global infrastructure is always reachable");
    }

    #[test]
    fn same_module_dependency_passes() {
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[
                ProviderDescriptor {
                    name: "AuthzAbility",
                    provides: || TypeId::of::<UsersService>(),
                    provider: || TypeId::of::<UsersService>(),
                    injects: no_deps,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
                ProviderDescriptor {
                    name: "AppGuard",
                    provides: || TypeId::of::<AppGuard>(),
                    provider: || TypeId::of::<AppGuard>(),
                    injects: billing_deps,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
            ],
        };
        validate_access_graph(
            &[&app],
            &[TypeId::of::<AppMod>()],
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect("a provider may depend on another provider of the same module");
    }

    #[test]
    fn imported_module_dependency_passes() {
        let users = users_module();
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<UsersMod>()],
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: billing_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<BillingMod>(), || TypeId::of::<UsersMod>()],
            providers: &[],
        };
        validate_access_graph(
            &[&app, &billing, &users],
            &[TypeId::of::<AppMod>()],
            &global(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect("an imported module's provider is reachable");
    }

    #[test]
    fn a_layer_a_site_of_the_host_binds_needs_the_import_an_injected_dependency_needs() {
        let users = users_module();
        let billing = |imports: &'static [fn() -> TypeId]| ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports,
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<BillingMod>(), || TypeId::of::<UsersMod>()],
            providers: &[],
        };
        let bound = LinkedDeclarations {
            layers: HostDependencies::from([(
                TypeId::of::<BillingService>(),
                vec![(TypeId::of::<UsersService>(), "UsersService")],
            )]),
            ..LinkedDeclarations::default()
        };
        let check = |billing: &ModuleDescriptor| {
            validate_access_graph(
                &[&app, billing, &users],
                &[TypeId::of::<AppMod>()],
                &global(),
                &HashSet::new(),
                &HashSet::new(),
                &HashSet::new(),
                &bound,
            )
        };

        let Err(AccessError::CrossModule(refused)) = check(&billing(&[])) else {
            panic!("a layer from a module the host's never imports must be refused");
        };
        assert_eq!(
            (refused.consumer, refused.dependency, refused.owner),
            ("BillingService", "UsersService", "UsersModule"),
        );
        check(&billing(&[|| TypeId::of::<UsersMod>()]))
            .expect("the import that licenses an injection licenses the layer");
    }

    #[test]
    fn unimported_cross_module_dependency_is_rejected() {
        let users = users_module();
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: billing_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<BillingMod>(), || TypeId::of::<UsersMod>()],
            providers: &[],
        };
        let err = validate_access_graph(
            &[&app, &billing, &users],
            &[TypeId::of::<AppMod>()],
            &global(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect_err("reaching an unimported module must fail");

        let AccessError::CrossModule(err) = err else {
            panic!("a cross-module reach must be a CrossModule error, got {err:?}");
        };
        assert_eq!(err.consumer, "BillingService");
        assert_eq!(err.module, "BillingModule");
        assert_eq!(err.dependency, "UsersService");
        assert_eq!(err.owner, "UsersModule");
        let msg = err.to_string();
        assert!(msg.contains("BillingService"), "{msg}");
        assert!(msg.contains("UsersModule"), "{msg}");
    }

    #[test]
    fn a_dependency_no_module_provides_is_a_named_boot_error() {
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: billing_deps,
                inject_names: billing_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let err = validate_access_graph(
            &[&billing],
            &[TypeId::of::<BillingMod>()],
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect_err("a dependency no module provides must fail the boot");

        let AccessError::Missing(err) = err else {
            panic!("an unmet dependency must be a Missing error, got {err:?}");
        };
        assert_eq!(err.consumer, "BillingService");
        assert_eq!(err.module, "BillingModule");
        assert_eq!(err.dependency, "UsersService");
        let msg = err.to_string();
        assert!(msg.contains("BillingService"), "{msg}");
        assert!(msg.contains("UsersService"), "{msg}");
    }

    #[test]
    fn unimported_module_outside_the_root_tree_is_not_validated() {
        // BillingModule has a violation but is not reachable from the root.
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: billing_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[],
        };
        validate_access_graph(
            &[&app, &billing],
            &[TypeId::of::<AppMod>()],
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect("a module outside the root's import tree is not validated");
    }

    #[test]
    fn hand_written_root_without_descriptor_is_a_noop() {
        validate_access_graph(
            &[],
            &[TypeId::of::<AppMod>()],
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &LinkedDeclarations::default(),
        )
        .expect("a root with no descriptor validates trivially");
    }

    #[test]
    fn a_listed_provider_is_reachable() {
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "OrgsResolver",
                provides: || TypeId::of::<OrgsResolver>(),
                provider: || TypeId::of::<OrgsResolver>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let keys = reachable_provider_ids(
            &provider_order(&[&app], &[TypeId::of::<AppMod>()]),
            &HashSet::new(),
        );
        assert!(keys.contains(&TypeId::of::<OrgsResolver>()));
    }

    #[test]
    fn a_provider_bound_as_dyn_is_reachable_and_ranked_under_its_own_type() {
        trait Port {}
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "dyn Port",
                provides: || TypeId::of::<std::sync::Arc<dyn Port>>(),
                provider: || TypeId::of::<OrgsResolver>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let order = provider_order(&[&app], &[TypeId::of::<AppMod>()]);
        let rank = ProviderOrder::new(order.iter().copied());
        assert!(rank.rank(TypeId::of::<OrgsResolver>()) < usize::MAX);
        let keys = reachable_provider_ids(&order, &HashSet::new());
        assert!(keys.contains(&TypeId::of::<OrgsResolver>()));
        assert!(keys.contains(&TypeId::of::<std::sync::Arc<dyn Port>>()));
    }

    #[test]
    fn a_provider_listed_only_in_an_unreachable_module_is_not_reachable() {
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "OrgsResolver",
                provides: || TypeId::of::<OrgsResolver>(),
                provider: || TypeId::of::<OrgsResolver>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[],
        };
        let keys = reachable_provider_ids(
            &provider_order(&[&app, &billing], &[TypeId::of::<AppMod>()]),
            &HashSet::new(),
        );
        assert!(!keys.contains(&TypeId::of::<OrgsResolver>()));
    }

    #[test]
    fn global_keys_are_reachable() {
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[],
        };
        let keys = reachable_provider_ids(
            &provider_order(&[&app], &[TypeId::of::<AppMod>()]),
            &global(),
        );
        assert!(keys.contains(&TypeId::of::<Db>()));
    }

    #[test]
    fn the_injection_closure_follows_every_declared_injection_and_stops_at_what_none_declares() {
        let users = users_module();
        let billing = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BillingModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<UsersMod>()],
            providers: &[ProviderDescriptor {
                name: "BillingService",
                provides: || TypeId::of::<BillingService>(),
                provider: || TypeId::of::<BillingService>(),
                injects: billing_deps,
                inject_names: billing_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let descriptors = [&billing, &users];
        assert_eq!(
            injection_closure(&descriptors, TypeId::of::<BillingService>()),
            HashSet::from([
                TypeId::of::<BillingService>(),
                TypeId::of::<UsersService>(),
                TypeId::of::<Db>(),
            ])
        );
        assert_eq!(
            injection_closure(&descriptors, TypeId::of::<OrgsResolver>()),
            HashSet::from([TypeId::of::<OrgsResolver>()])
        );
    }

    // Named against the alphabet and declared against the dependencies.
    struct Zdb;
    struct Mrepo;
    struct Aservice;

    fn injects_zdb() -> Vec<TypeId> {
        vec![TypeId::of::<Zdb>()]
    }

    fn injects_mrepo() -> Vec<TypeId> {
        vec![TypeId::of::<Mrepo>()]
    }

    #[test]
    fn a_provider_ranks_after_everything_it_injects_at_any_depth() {
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[
                ProviderDescriptor {
                    name: "Aservice",
                    provides: || TypeId::of::<Aservice>(),
                    provider: || TypeId::of::<Aservice>(),
                    injects: injects_mrepo,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
                ProviderDescriptor {
                    name: "Mrepo",
                    provides: || TypeId::of::<Mrepo>(),
                    provider: || TypeId::of::<Mrepo>(),
                    injects: no_deps,
                    inject_names: no_names,
                    injects_optional: injects_zdb,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
                ProviderDescriptor {
                    name: "Zdb",
                    provides: || TypeId::of::<Zdb>(),
                    provider: || TypeId::of::<Zdb>(),
                    injects: no_deps,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
            ],
        };
        assert_eq!(
            dependency_order(&[&app], &[TypeId::of::<AppMod>()], &HashSet::new()),
            [
                TypeId::of::<Zdb>(),
                TypeId::of::<Mrepo>(),
                TypeId::of::<Aservice>()
            ],
        );
    }

    trait Port {}

    fn injects_port() -> Vec<TypeId> {
        vec![TypeId::of::<std::sync::Arc<dyn Port>>()]
    }

    fn also_its_own_type() -> Vec<(TypeId, &'static str)> {
        vec![(TypeId::of::<Zdb>(), "Zdb")]
    }

    #[test]
    fn a_provider_bound_as_dyn_ranks_under_its_own_type_before_what_injects_the_trait() {
        let app = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AppModule",
            origin: module_path!(),
            imports: &[],
            providers: &[
                ProviderDescriptor {
                    name: "Aservice",
                    provides: || TypeId::of::<Aservice>(),
                    provider: || TypeId::of::<Aservice>(),
                    injects: injects_port,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: provides_only_itself,
                },
                ProviderDescriptor {
                    name: "dyn Port",
                    provides: || TypeId::of::<std::sync::Arc<dyn Port>>(),
                    provider: || TypeId::of::<Zdb>(),
                    injects: no_deps,
                    inject_names: no_names,
                    injects_optional: no_deps,
                    inject_optional_names: no_names,
                    injects_per_request: no_per_request,
                    inject_remedies: no_remedies,
                    pooled: Vec::new,
                    also_provides: also_its_own_type,
                },
            ],
        };
        assert_eq!(
            dependency_order(&[&app], &[TypeId::of::<AppMod>()], &HashSet::new()),
            [TypeId::of::<Zdb>(), TypeId::of::<Aservice>()],
        );
    }

    struct CMod;

    #[test]
    fn unrelated_providers_rank_imports_first_as_declared_then_the_importer() {
        let b = ModuleDescriptor {
            module: || TypeId::of::<BillingMod>(),
            name: "BModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "Mrepo",
                provides: || TypeId::of::<Mrepo>(),
                provider: || TypeId::of::<Mrepo>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let c = ModuleDescriptor {
            module: || TypeId::of::<CMod>(),
            name: "CModule",
            origin: module_path!(),
            imports: &[],
            providers: &[ProviderDescriptor {
                name: "Zdb",
                provides: || TypeId::of::<Zdb>(),
                provider: || TypeId::of::<Zdb>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let a = ModuleDescriptor {
            module: || TypeId::of::<AppMod>(),
            name: "AModule",
            origin: module_path!(),
            imports: &[|| TypeId::of::<BillingMod>(), || TypeId::of::<CMod>()],
            providers: &[ProviderDescriptor {
                name: "Aservice",
                provides: || TypeId::of::<Aservice>(),
                provider: || TypeId::of::<Aservice>(),
                injects: no_deps,
                inject_names: no_names,
                injects_optional: no_deps,
                inject_optional_names: no_names,
                injects_per_request: no_per_request,
                inject_remedies: no_remedies,
                pooled: Vec::new,
                also_provides: provides_only_itself,
            }],
        };
        let (modules, root) = ([&a, &c, &b], [TypeId::of::<AppMod>()]);
        let imports_first = [
            TypeId::of::<Mrepo>(),
            TypeId::of::<Zdb>(),
            TypeId::of::<Aservice>(),
        ];
        assert_eq!(
            dependency_order(&modules, &root, &HashSet::new()),
            imports_first
        );
        let order = ProviderOrder::new(provider_order(&modules, &root))
            .imports_first(provider_order_imports_first(&modules, &root));
        let own = TypeId::of::<Aservice>();
        assert_eq!(order.rank(own), 0, "declared first");
        assert_eq!(
            imports_first.map(|key| order.rank_imports_first(key)),
            [0, 1, 2]
        );
    }

    #[test]
    fn a_folder_holds_what_is_written_below_it_and_the_innermost_decides() {
        let module = |module, origin| ModuleDescriptor {
            module,
            name: "",
            origin,
            imports: &[],
            providers: &[],
        };
        let orders = module(TypeId::of::<AppMod>, "shop::orders::module");
        let refunds = module(TypeId::of::<UsersMod>, "shop::orders::refunds::module");
        let crate_root = module(TypeId::of::<BillingMod>, "billing");
        let folders = ModuleFolders::from_descriptors(
            &[&refunds, &orders, &crate_root],
            &[&orders, &crate_root],
        );
        for (origin, imported) in [
            ("shop::orders", Some(true)),
            ("shop::orders::entities::order", Some(true)),
            ("shop::orders::refunds::entity", Some(false)),
            ("billing::entity", Some(true)),
            ("shop::orders_archive::entity", None),
            ("shop", None),
        ] {
            assert_eq!(folders.imports(origin), imported, "{origin}");
        }
    }
}
