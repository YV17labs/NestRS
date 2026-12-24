//! Covers `src/field_probe.rs`: what a host makes itself keeps its `Default` with
//! no line added, whatever it holds inside another type and whatever its name is
//! elsewhere.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use nest_rs_core::{App, injectable, module};

#[injectable]
struct Clock;

/// What a provider is named elsewhere, and none here.
mod theirs {
    #[derive(Default)]
    pub(super) struct Clock {
        pub(super) ticks: u8,
    }
}

type Shelf = Arc<Mutex<Vec<u8>>>;

#[injectable]
struct Registry<T: Default + Send + Sync + 'static> {
    #[inject]
    clock: Arc<Clock>,
    served: u64,
    #[cfg(not(test))]
    compiled_out: NoSuchType,
    #[cfg(not(test))]
    #[inject]
    gone: Arc<NoSuchType>,
    #[cfg(not(test))]
    #[inject]
    gone_port: Option<Arc<dyn NoSuchTrait>>,
    #[cfg(test)]
    #[inject]
    kept: Option<Arc<Clock>>,
    count: AtomicU64,
    name: &'static str,
    routes: HashMap<String, u16>,
    ran: Option<fn(&str) -> usize>,
    clocks: Vec<Arc<Clock>>,
    last: Mutex<Option<Arc<Clock>>>,
    lazily: OnceLock<Arc<Clock>>,
    shelf: Shelf,
    namesake: theirs::Clock,
    spare: Option<theirs::Clock>,
    own: T,
    owned: Vec<T>,
}

/// Built by its own `Default`, since it injects nothing.
#[injectable]
struct Counter<const FIRST: u64> {
    next: AtomicU64,
    #[cfg(test)]
    seen: Vec<u64>,
    #[cfg(not(test))]
    seen: NoSuchType,
}

impl<const FIRST: u64> Default for Counter<FIRST> {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(FIRST),
            seen: vec![FIRST],
        }
    }
}

#[module(providers = [Clock, Registry<Option<Arc<Clock>>>, Counter<7>])]
struct RegistryModule;

#[tokio::test]
async fn what_a_host_makes_itself_keeps_its_default() {
    let app = App::builder()
        .module::<RegistryModule>()
        .build()
        .await
        .expect("a host's own state is no dependency");
    let container = app.container();
    let registry = container
        .get::<Registry<Option<Arc<Clock>>>>()
        .expect("a provider");

    assert_eq!(registry.served, 0);
    assert_eq!(registry.count.load(Ordering::Relaxed), 0);
    assert_eq!(registry.name, "");
    assert!(registry.routes.is_empty() && registry.clocks.is_empty() && registry.owned.is_empty());
    assert!(registry.last.lock().expect("unpoisoned").is_none());
    assert!(registry.shelf.lock().expect("unpoisoned").is_empty());
    assert!(registry.lazily.get().is_none() && registry.ran.is_none());
    assert_eq!(registry.namesake.ticks, 0);
    assert!(registry.spare.is_none() && registry.own.is_none());
    let clock = container.get::<Clock>().expect("a provider");
    assert!(Arc::ptr_eq(&registry.clock, &clock));
    let kept = registry.kept.as_ref().expect("its condition holds");
    assert!(Arc::ptr_eq(kept, &clock));

    let counter = container.get::<Counter<7>>().expect("a provider");
    assert_eq!(counter.next.load(Ordering::Relaxed), 7);
    assert_eq!(counter.seen, [7], "built by its own `Default`");
}
