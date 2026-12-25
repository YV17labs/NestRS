//! The per-site guard chain: what an in-band edge composes once per site, at
//! the wiring step, and then runs on every operation.

use std::any::TypeId;

use nest_rs_core::__private::{
    MetaLevels, ResolvedLayer, compose_chain, dedup_bucket, log_effective_chain, meta_levels,
    resolve_scoped,
};
use nest_rs_core::{Container, Handler, LayerSite, UnresolvedLayerError};

use crate::Guard;
use crate::registry::{GuardSpec, resolve_global_guards};

/// The scope-tagged guard declarations of one operation site, as the decorator
/// knows them.
pub struct SiteChainSources {
    /// `#[use_guards(...)]` on the provider — the resolver struct, the MCP host, a
    /// gateway's that check a message.
    pub provider: Vec<GuardSpec>,
    /// `#[use_guards(...)]` beside the operation.
    pub method: Vec<GuardSpec>,
    /// `#[force_guards(...)]` — replay these even when a broader scope has them.
    pub force: Vec<TypeId>,
}

/// What a site composes of the app-wide guard pool into its chain.
///
/// An operation takes it whole, and one beneath a site that already ran it what the pool
/// has yet to read there, if anything.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum GlobalBucket<'a> {
    /// Fold the pool in, deduped against the narrower scopes.
    Fold,
    /// Compose as if the app listed none: the site in front of this one ran it, deciding
    /// about that site, so what the provider or the operation binds decides here, the pool
    /// listing it or not.
    Ignore,
    /// As [`Ignore`](Self::Ignore), but for the guards that may read a `#[meta]` this
    /// handler or its host declares, which the site in front of it has not.
    Readers(&'a Handler),
}

/// Resolve, dedup and order one site's chain — an in-band operation's or a
/// WebSocket message's.
///
/// The app-wide pool is folded in: this site runs each guard's
/// [`check`](Guard::check), which the endpoint request's `check_http` never
/// stands in for, unless `bucket` leaves it out ([`GlobalBucket::Ignore`]).
pub fn compose_site_chain(
    container: &Container,
    route_label: &str,
    sources: SiteChainSources,
    bucket: GlobalBucket,
) -> Result<Vec<ResolvedLayer<dyn Guard>>, UnresolvedLayerError> {
    let pool = || dedup_bucket(resolve_global_guards(container));
    let global = match bucket {
        GlobalBucket::Ignore => Vec::new(),
        GlobalBucket::Fold => pool(),
        GlobalBucket::Readers(handler) => {
            let MetaLevels { host, method } = meta_levels(handler);
            let may_read = |guard: &ResolvedLayer<dyn Guard>| {
                guard.layer.__may_read_meta(method) || guard.layer.__may_read_meta(host)
            };
            pool().into_iter().filter(may_read).collect()
        }
    };
    let provider = resolve_scoped(container, &sources.provider, LayerSite::Host, route_label)?;
    let method = resolve_scoped(container, &sources.method, LayerSite::Method, route_label)?;

    let chain = compose_chain::<dyn Guard>(global, provider, method, &sources.force, route_label);
    log_effective_chain(route_label, "guards", &chain);
    Ok(chain)
}

/// Guards in the order they run.
type Guards = Vec<ResolvedLayer<dyn Guard>>;

/// Split the global pool at the first guard `covers` names, an endpoint's own
/// guards running every one of them: the guards listed before that one, then
/// the rest, every covered guard left to the endpoint's. Run head, the
/// endpoint's guards, tail, and they sit where the pool placed the
/// authentication they carry, ahead of a pooled guard reading the principal;
/// with nothing covered they run after the whole pool.
pub fn split_at_covered(pool: Guards, covers: &[TypeId]) -> (Guards, Guards) {
    let covered = |entry: &ResolvedLayer<dyn Guard>| covers.contains(&entry.type_id);
    let mut head = pool;
    let at = head.iter().position(covered).unwrap_or(head.len());
    let mut tail = head.split_off(at);
    tail.retain(|entry| !covered(entry));
    (head, tail)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use nest_rs_core::{Layer, UnitContext};

    use super::*;
    use crate::Denial;

    #[derive(Layer)]
    struct First;
    #[derive(Layer)]
    struct Covered;
    #[derive(Layer)]
    struct Middle;
    #[derive(Layer)]
    struct AlsoCovered;
    #[derive(Layer)]
    struct Last;

    macro_rules! admit_all {
        ($($guard:ident),*) => {$(
            #[async_trait]
            impl Guard for $guard {
                async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
                    Ok(())
                }
            }
        )*};
    }

    admit_all!(First, Covered, Middle, AlsoCovered, Last);

    fn entry<G: Guard>(guard: G) -> ResolvedLayer<dyn Guard> {
        ResolvedLayer {
            type_id: TypeId::of::<G>(),
            name: std::any::type_name::<G>(),
            source: LayerSite::Global,
            layer: Arc::new(guard),
        }
    }

    fn pool() -> Vec<ResolvedLayer<dyn Guard>> {
        vec![
            entry(First),
            entry(Covered),
            entry(Middle),
            entry(AlsoCovered),
            entry(Last),
        ]
    }

    fn ids(chain: &[ResolvedLayer<dyn Guard>]) -> Vec<TypeId> {
        chain.iter().map(|entry| entry.type_id).collect()
    }

    #[test]
    fn endpoint_guards_sit_at_the_first_guard_they_name_and_run_every_named_one() {
        let covers = [TypeId::of::<Covered>(), TypeId::of::<AlsoCovered>()];
        let (head, tail) = split_at_covered(pool(), &covers);
        assert_eq!(ids(&head), [TypeId::of::<First>()]);
        assert_eq!(ids(&tail), [TypeId::of::<Middle>(), TypeId::of::<Last>()]);
    }

    #[test]
    fn endpoint_guards_naming_nothing_in_the_pool_run_after_it() {
        let (head, tail) = split_at_covered(pool(), &[TypeId::of::<u8>()]);
        assert_eq!(ids(&head).len(), 5);
        assert!(ids(&tail).is_empty());
    }

    #[test]
    fn endpoint_guards_naming_the_whole_pool_run_alone() {
        let covers = [
            TypeId::of::<First>(),
            TypeId::of::<Covered>(),
            TypeId::of::<Middle>(),
            TypeId::of::<AlsoCovered>(),
            TypeId::of::<Last>(),
        ];
        let (head, tail) = split_at_covered(pool(), &covers);
        assert!(ids(&head).is_empty());
        assert!(ids(&tail).is_empty());
    }
}
