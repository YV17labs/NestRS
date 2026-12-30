//! [`InMemoryThrottlerStore`] — the in-process fixed-window counter, plus the
//! [`ThrottlerStore`] trait every backend implements.
//!
//! Each bucket expires against **its own** window, never the current caller's,
//! so a short-window route cannot purge a long-window route's counter; a
//! refusal's wait is what is left of that window too. Which bucket a full
//! table drops is [`InMemoryThrottlerStore`]'s to say.
//!
//! **Scope is per-process**: N replicas give a client up to N× the configured
//! limit; a shared store the app binds counts across them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use parking_lot::Mutex;

use crate::error::ThrottlerStoreError;
use crate::throttle::Throttle;

/// Cap on distinct throttle keys in each of the store's two tables; each of a
/// table's [`SHARDS`] shards carries `MAX_KEYS / SHARDS`.
pub(crate) const MAX_KEYS: usize = 10_000;

/// Number of independently locked shards: a hit contends only with hits on its
/// shard. Power of two, so the index is a mask.
const SHARDS: usize = 16;

/// Per-shard key cap — see [`MAX_KEYS`].
const MAX_KEYS_PER_SHARD: usize = MAX_KEYS / SHARDS;

/// Run the O(n) expiry sweep only once every `SWEEP_INTERVAL` hits on a shard,
/// and when a new key meets it full; a key's own window still resets on its
/// next hit.
const SWEEP_INTERVAL: u32 = 128;

/// The outcome of counting one request against a rate limit, built through
/// [`Decision::allowed`] / [`Decision::denied`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Decision {
    /// Whether the request is permitted.
    pub allowed: bool,
    /// When denied, time until the window resets (for the `Retry-After` header).
    pub retry_after: Duration,
}

impl Decision {
    /// A permitted request.
    pub fn allowed() -> Self {
        Self {
            allowed: true,
            retry_after: Duration::ZERO,
        }
    }

    /// A denied request; `retry_after` is the time until the window resets
    /// (surfaced to the client as `Retry-After`).
    pub fn denied(retry_after: Duration) -> Self {
        Self {
            allowed: false,
            retry_after,
        }
    }
}

/// How long [`ThrottlerGuard`](crate::ThrottlerGuard) waits on
/// [`ThrottlerStore::hit`] before it treats the store as one that cannot
/// answer: **18 seconds**.
///
/// **A net under the store, never the store's budget**: past it the guard denies
/// for the whole window, fail closed, and says so at `warn`. It sits above
/// `RedisThrottlerStore`'s per-command budget (`<PREFIX>_REDIS__CONNECT_TIMEOUT_SECS`,
/// 10 s by default), so it never pre-empts a named cause, and below the HTTP
/// request timeout (`<PREFIX>_HTTP__REQUEST_TIMEOUT_SECS`, 20 s), so a hung store
/// reads the same on every edge.
pub const HIT_TIMEOUT: Duration = Duration::from_secs(18);

/// Contract a rate-limit backend fulfils for [`crate::ThrottlerGuard`]. The
/// in-process [`InMemoryThrottlerStore`] is the default; a shared-store implementor
/// swaps in through its own module.
///
/// **`hit` answers within [`HIT_TIMEOUT`], or is treated as unable to**: a
/// networked store bounds each command it sends. A call is dropped where it
/// stands at the bound, so a store keeps no state a dropped call would have had
/// to undo.
///
/// **On failure**, the guard alone decides, and it fails closed: an `Err`, a
/// call still unanswered at [`HIT_TIMEOUT`] and a panic each deny the caller
/// for the whole window, the first two said at `warn`, the panic at `error`,
/// naming the store and never the key. A store returns its error and logs
/// nothing of its own, so the event is said once.
///
/// **A connection's bucket comes under a key each reconnect mints anew**, and
/// its hits reach a store through [`hit`](Self::hit) like any other caller's. A
/// store that cannot tell them apart holds every live bucket to its window's
/// end, as `RedisThrottlerStore` does: a bounded table refusing a new key once full
/// lets one client refuse every other caller by reconnecting.
/// [`InMemoryThrottlerStore`] counts connections in a table of their own.
#[async_trait]
pub trait ThrottlerStore: Send + Sync + 'static {
    /// Count one hit for `key` under `limit`. Answers whether the request is
    /// allowed and, when denied, the `Retry-After`: the time left in the
    /// bucket's own window — or why it could not count.
    async fn hit(&self, key: &str, limit: Throttle) -> Result<Decision, ThrottlerStoreError>;

    /// The name the guard reports this store under when it cannot count a hit:
    /// an error, silence past [`HIT_TIMEOUT`] or a panic; defaults to the
    /// implementor's type name, which a line says without its path.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Whether this store's counters live in this process's memory alone. One
    /// whose counters leave it is handed each bucket's subject as a hash under
    /// the deployment's encryption key ([`EncryptionConfig`](nest_rs_encryption::EncryptionConfig)),
    /// and the boot refuses it without that key. `false` unless a store says otherwise.
    fn in_process(&self) -> bool {
        false
    }

    /// Count one hit of a caller that is a connection, as [`hit`](Self::hit)
    /// does unless the store says otherwise, as [`InMemoryThrottlerStore`] does by
    /// counting connections in a table of their own.
    #[doc(hidden)]
    async fn __hit_for_connection(
        &self,
        key: &str,
        limit: Throttle,
    ) -> Result<Decision, ThrottlerStoreError> {
        self.hit(key, limit).await
    }
}

struct Window {
    start: Instant,
    count: u32,
    /// The window this bucket was opened under: its reset, its expiry and the
    /// wait a refusal tells read it, never the current caller's.
    window: Duration,
    /// Whether a hit of this window was refused: its caller was told to wait the
    /// window out, so a full shard drops the bucket last, if ever ([`Victim`]).
    refused: bool,
}

impl Window {
    /// A bucket opened at `now` under `limit`'s window, nothing counted.
    fn opened(now: Instant, limit: Throttle) -> Self {
        Self {
            start: now,
            count: 0,
            window: limit.window(),
            refused: false,
        }
    }

    /// Whether the window is still running at `now`.
    fn is_live(&self, now: Instant) -> bool {
        now.duration_since(self.start) < self.window
    }

    /// Count one hit at `now`: refused once the count passes the limit handed,
    /// the wait what is left of this bucket's own window.
    fn hit(&mut self, now: Instant, limit: Throttle) -> Decision {
        if !self.is_live(now) {
            *self = Self::opened(now, limit);
        }
        self.count = self.count.saturating_add(1);
        if self.count <= limit.limit() && self.count != u32::MAX {
            return Decision::allowed();
        }
        self.refused = true;
        Decision::denied(self.window.saturating_sub(now.duration_since(self.start)))
    }
}

/// Which bucket a full shard drops for a key it does not hold: the oldest
/// among those it may drop.
#[derive(Clone, Copy)]
enum Victim {
    /// One that never refused: dropping a refusal would reset it for a caller
    /// minting fresh keys. A shard holding refusals alone refuses the key.
    UnrefusedOnly,
    /// One that never refused, else a refusal: a connection's caller reopens a
    /// bucket by reconnecting, so no key is refused for want of room, and a
    /// refusal goes only when nothing else can.
    RefusedLast,
}

/// The in-process default [`ThrottlerStore`] — fixed-window counters in a
/// bounded map. Which limit applies and **who** a hit belongs to are the port's
/// answers, never a store's.
///
/// **Two tables, each of ten thousand keys over sixteen shards**: one for
/// connections' buckets, one for every other caller's. A key falls in a shard by
/// its hash, and a shard full when a new key arrives first drops its elapsed
/// buckets.
///
/// - **Every caller but a connection**: the full shard then drops its oldest
///   bucket that never refused, and a shard holding refusals alone refuses the
///   new key for the handed limit's window, so no caller minting fresh keys
///   resets a denial.
/// - **A connection**: the full shard drops its oldest bucket that never
///   refused, or, holding refusals alone, its oldest refusal, and so refuses no
///   key for want of room. A reconnect opens a new bucket, so a dropped refusal
///   gives its caller nothing a reconnect does not; past about ten thousand live
///   connection buckets, the oldest that never refused start their count afresh.
pub struct InMemoryThrottlerStore {
    /// Every bucket but a connection's.
    shards: Box<[Shard]>,
    /// The connections' buckets, apart, so they fill no shard another caller needs.
    connections: Box<[Shard]>,
}

/// One independently locked slice of the key space.
struct Shard {
    windows: Mutex<HashMap<String, Window>>,
    /// Hit counter driving this shard's amortized expiry sweep; only its value mod
    /// [`SWEEP_INTERVAL`] matters.
    hits: AtomicU32,
}

impl Default for Shard {
    fn default() -> Self {
        Self {
            windows: Mutex::new(HashMap::new()),
            hits: AtomicU32::new(0),
        }
    }
}

impl Default for InMemoryThrottlerStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryThrottlerStore {
    /// An empty store.
    pub fn new() -> Self {
        let table = || (0..SHARDS).map(|_| Shard::default()).collect();
        Self {
            shards: table(),
            connections: table(),
        }
    }

    /// The shard of `shards` owning `key`, hashed independently of `HashMap`'s own
    /// seed so a key stays in one shard.
    fn shard_in<'s>(shards: &'s [Shard], key: &str) -> &'s Shard {
        use std::hash::{BuildHasher, RandomState};
        use std::sync::LazyLock;

        // One seed per process: shard placement must be stable across hits, and
        // still unpredictable to a caller trying to pile keys onto one shard.
        static SEED: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        let index = SEED.hash_one(key) as usize % SHARDS;
        &shards[index]
    }

    /// The shard owning `key`, hashed independently of `HashMap`'s own seed so a
    /// key stays in one shard.
    fn shard(&self, key: &str) -> &Shard {
        Self::shard_in(&self.shards, key)
    }

    /// Count one hit for `key` under `limit`. Fixed window: the first hit opens
    /// the bucket's window, of the handed limit's length; a hit is refused once
    /// the count passes the limit handed with it, and told to wait what is left
    /// of the bucket's window.
    ///
    /// **Saturation is denial**: once the counter reaches `u32::MAX` the decision
    /// is `denied` until the window elapses, even under a `u32::MAX` limit.
    pub fn hit(&self, key: &str, limit: Throttle) -> Decision {
        Self::count(self.shard(key), key, limit, Victim::UnrefusedOnly)
    }

    /// Count one hit of a connection, as [`hit`](Self::hit) counts, in the
    /// connections' table: no key is refused for want of room.
    fn hit_for_connection(&self, key: &str, limit: Throttle) -> Decision {
        Self::count(
            Self::shard_in(&self.connections, key),
            key,
            limit,
            Victim::RefusedLast,
        )
    }

    /// Count one hit for `key` in `shard`, which, full, makes room by `victim`.
    fn count(shard: &Shard, key: &str, limit: Throttle, victim: Victim) -> Decision {
        let now = Instant::now();
        let mut windows = shard.windows.lock();
        let due = shard
            .hits
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(SWEEP_INTERVAL);
        if due {
            windows.retain(|_, window| window.is_live(now));
        }
        if let Some(window) = windows.get_mut(key) {
            return window.hit(now, limit);
        }
        if windows.len() >= MAX_KEYS_PER_SHARD {
            windows.retain(|_, window| window.is_live(now));
        }
        if windows.len() >= MAX_KEYS_PER_SHARD {
            let victim = match victim {
                Victim::UnrefusedOnly => windows
                    .iter()
                    .filter(|(_, window)| !window.refused)
                    .min_by_key(|(_, window)| window.start),
                Victim::RefusedLast => windows
                    .iter()
                    .min_by_key(|(_, window)| (window.refused, window.start)),
            }
            .map(|(key, _)| key.clone());
            match victim {
                Some(oldest) => {
                    windows.remove(&oldest);
                }
                None => return Decision::denied(limit.window()),
            }
        }
        let mut window = Window::opened(now, limit);
        let decision = window.hit(now, limit);
        windows.insert(key.to_owned(), window);
        decision
    }
}

#[async_trait]
impl ThrottlerStore for InMemoryThrottlerStore {
    async fn hit(&self, key: &str, limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        Ok(Self::hit(self, key, limit))
    }

    async fn __hit_for_connection(
        &self,
        key: &str,
        limit: Throttle,
    ) -> Result<Decision, ThrottlerStoreError> {
        Ok(self.hit_for_connection(key, limit))
    }

    fn in_process(&self) -> bool {
        true
    }
}

/// What the boot tells you when two vendor bindings both bound the store,
/// shared with every store adapter as part of the store contract.
pub const BACKEND_REMEDY: &str = "Import exactly one throttler store binding: \
                                  `nest_rs::redis::RedisThrottlerModule` shares the counters \
                                  across instances; with none, they stay in this process.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_the_limit_then_denies_within_the_window() {
        let throttler = InMemoryThrottlerStore::new();
        let limit = Throttle::new(2, Duration::from_secs(60));

        assert!(throttler.hit("k", limit).allowed);
        assert!(throttler.hit("k", limit).allowed);
        let third = throttler.hit("k", limit);
        assert!(!third.allowed, "the third hit exceeds the limit of 2");
        assert!(third.retry_after > Duration::ZERO);

        assert!(throttler.hit("other", limit).allowed);
    }

    #[test]
    fn count_saturates_without_panicking_and_denies_at_u32_max() {
        let throttler = InMemoryThrottlerStore::new();
        let limit = Throttle::new(u32::MAX, Duration::from_secs(60));

        // One shy of saturation, set directly: billions of real hits would dominate
        // the test runtime.
        {
            let mut windows = throttler.shard("k").windows.lock();
            windows.insert(
                "k".to_owned(),
                Window {
                    start: Instant::now(),
                    count: u32::MAX - 1,
                    window: Duration::from_secs(60),
                    refused: false,
                },
            );
        }

        let decision = throttler.hit("k", limit);
        assert!(
            !decision.allowed,
            "saturation must be treated as denial, even when limit == u32::MAX",
        );

        let next = throttler.hit("k", limit);
        assert!(!next.allowed, "saturated count must remain denied");
        assert_eq!(
            throttler.shard("k").windows.lock().get("k").unwrap().count,
            u32::MAX,
            "saturating_add caps at u32::MAX",
        );
    }

    #[test]
    fn a_short_window_hit_does_not_evict_a_long_window_bucket() {
        let throttler = InMemoryThrottlerStore::new();
        let long = Throttle::new(2, Duration::from_secs(60));
        let short = Throttle::new(100, Duration::from_millis(10));

        assert!(throttler.hit("long", long).allowed);
        assert!(throttler.hit("long", long).allowed);
        assert!(
            !throttler.hit("long", long).allowed,
            "long-window bucket is now over its limit of 2",
        );

        // This later hit triggers the eviction pass.
        assert!(throttler.hit("short", short).allowed);
        std::thread::sleep(Duration::from_millis(20));
        assert!(throttler.hit("short", short).allowed);

        {
            let windows = throttler.shard("long").windows.lock();
            let long_bucket = windows
                .get("long")
                .expect("long-window bucket must survive a short-window eviction pass");
            assert_eq!(long_bucket.count, 3, "long-window counter was not reset");
        }
        assert!(
            !throttler.hit("long", long).allowed,
            "long-window limit still enforced after the short-window hit",
        );
    }

    #[test]
    fn eviction_skips_a_denying_bucket_and_removes_an_allowed_one() {
        // The OLDEST bucket is the denying one.
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        // Capacity is per shard, so fill the shard the newcomer will land in.
        let shard = throttler.shard("newcomer");
        {
            let mut windows = shard.windows.lock();
            windows.insert(
                "deny".to_owned(),
                Window {
                    start: now - Duration::from_secs(5), // oldest
                    count: 5,
                    window: Duration::from_secs(60),
                    refused: true,
                },
            );
            for i in 0..(MAX_KEYS_PER_SHARD - 1) {
                windows.insert(
                    format!("ok{i}"),
                    Window {
                        start: now - Duration::from_secs(1), // newer than "deny"
                        count: 1,
                        window: Duration::from_secs(60),
                        refused: false,
                    },
                );
            }
        }

        let _ = throttler.hit("newcomer", Throttle::new(100, Duration::from_secs(60)));

        let windows = shard.windows.lock();
        assert!(
            windows.contains_key("deny"),
            "an over-limit in-window bucket must never be evicted",
        );
        assert_eq!(
            windows.get("deny").unwrap().count,
            5,
            "the denying bucket's counter must not be reset by eviction",
        );
        assert!(
            windows.contains_key("newcomer"),
            "the new key was admitted by evicting an allowed bucket",
        );
    }

    #[test]
    fn a_full_table_of_denying_buckets_refuses_new_keys_fail_closed() {
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        let shard = throttler.shard("newcomer");
        {
            let mut windows = shard.windows.lock();
            for i in 0..MAX_KEYS_PER_SHARD {
                windows.insert(
                    format!("deny{i}"),
                    Window {
                        start: now,
                        count: 9,
                        window: Duration::from_secs(60),
                        refused: true,
                    },
                );
            }
        }

        let decision = throttler.hit("newcomer", Throttle::new(5, Duration::from_secs(30)));
        assert!(
            !decision.allowed,
            "a new key must be refused fail-closed when every bucket is actively denying",
        );

        let windows = shard.windows.lock();
        assert_eq!(
            windows.len(),
            MAX_KEYS_PER_SHARD,
            "the shard stays full — no denial evicted, no newcomer admitted",
        );
        assert!(
            !windows.contains_key("newcomer"),
            "the refused key must not be inserted",
        );
    }

    #[test]
    fn a_full_shard_of_connections_keeps_a_refusal_while_a_bucket_that_never_refused_can_go() {
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        let shard = InMemoryThrottlerStore::shard_in(&throttler.connections, "newcomer");
        {
            let mut windows = shard.windows.lock();
            windows.insert(
                "refused".to_owned(),
                Window {
                    start: now - Duration::from_secs(5),
                    count: 9,
                    window: Duration::from_secs(60),
                    refused: true,
                },
            );
            windows.insert(
                "oldest counting".to_owned(),
                Window {
                    start: now - Duration::from_secs(3),
                    count: 1,
                    window: Duration::from_secs(60),
                    refused: false,
                },
            );
            for i in 0..(MAX_KEYS_PER_SHARD - 2) {
                windows.insert(
                    format!("counting{i}"),
                    Window {
                        start: now - Duration::from_secs(1),
                        count: 1,
                        window: Duration::from_secs(60),
                        refused: false,
                    },
                );
            }
        }

        assert!(
            throttler
                .hit_for_connection("newcomer", Throttle::new(5, Duration::from_secs(30)))
                .allowed,
            "a connection is never refused for want of room"
        );

        let windows = shard.windows.lock();
        assert_eq!(windows.len(), MAX_KEYS_PER_SHARD);
        assert!(windows.contains_key("newcomer"));
        assert!(
            windows.contains_key("refused"),
            "a refusal outlives every bucket that never refused, however old"
        );
        assert!(
            !windows.contains_key("oldest counting"),
            "the oldest bucket that never refused made room"
        );
    }

    #[test]
    fn a_full_shard_of_connection_refusals_drops_its_oldest_and_refuses_no_connection() {
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        let shard = InMemoryThrottlerStore::shard_in(&throttler.connections, "newcomer");
        {
            let mut windows = shard.windows.lock();
            windows.insert(
                "oldest".to_owned(),
                Window {
                    start: now - Duration::from_secs(5),
                    count: 9,
                    window: Duration::from_secs(60),
                    refused: true,
                },
            );
            for i in 0..(MAX_KEYS_PER_SHARD - 1) {
                windows.insert(
                    format!("deny{i}"),
                    Window {
                        start: now - Duration::from_secs(1),
                        count: 9,
                        window: Duration::from_secs(60),
                        refused: true,
                    },
                );
            }
        }

        assert!(
            throttler
                .hit_for_connection("newcomer", Throttle::new(5, Duration::from_secs(30)))
                .allowed,
            "a connection is never refused for want of room"
        );

        let windows = shard.windows.lock();
        assert_eq!(windows.len(), MAX_KEYS_PER_SHARD);
        assert!(windows.contains_key("newcomer"));
        assert!(
            !windows.contains_key("oldest"),
            "the oldest bucket made room, though it refused"
        );
    }

    #[test]
    fn a_connection_s_bucket_and_another_caller_s_under_one_key_are_two() {
        let throttler = InMemoryThrottlerStore::new();
        let once = Throttle::new(1, Duration::from_secs(60));

        assert!(throttler.hit("k", once).allowed);
        assert!(
            throttler.hit_for_connection("k", once).allowed,
            "counted in a table of its own"
        );
        assert!(!throttler.hit("k", once).allowed);
        assert!(!throttler.hit_for_connection("k", once).allowed);

        for shard in [
            throttler.shard("k"),
            InMemoryThrottlerStore::shard_in(&throttler.connections, "k"),
        ] {
            let windows = shard.windows.lock();
            assert_eq!(windows.len(), 1);
            assert!(windows.contains_key("k"));
        }
    }

    #[test]
    fn a_new_key_meeting_a_full_shard_sweeps_the_elapsed_buckets_first() {
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        let shard = throttler.shard("newcomer");
        // Off the sweep's turn: only a full shard may run it.
        shard.hits.store(1, Ordering::Relaxed);
        {
            let mut windows = shard.windows.lock();
            for i in 0..MAX_KEYS_PER_SHARD {
                windows.insert(
                    format!("elapsed{i}"),
                    Window {
                        start: now - Duration::from_secs(2),
                        count: 9,
                        window: Duration::from_secs(1),
                        refused: true,
                    },
                );
            }
        }

        assert!(
            throttler
                .hit("newcomer", Throttle::new(5, Duration::from_secs(30)))
                .allowed,
            "a refusal whose window elapsed holds no room",
        );
        let windows = shard.windows.lock();
        assert_eq!(windows.len(), 1, "every elapsed bucket was swept");
        assert!(windows.contains_key("newcomer"));
    }

    #[test]
    fn a_hit_on_the_sweep_s_turn_drops_the_shard_s_elapsed_buckets() {
        let throttler = InMemoryThrottlerStore::new();
        let now = Instant::now();
        let shard = throttler.shard("newcomer");
        shard.hits.store(SWEEP_INTERVAL, Ordering::Relaxed);
        {
            let mut windows = shard.windows.lock();
            for (key, start) in [("elapsed", now - Duration::from_secs(61)), ("live", now)] {
                windows.insert(
                    key.to_owned(),
                    Window {
                        start,
                        count: 1,
                        window: Duration::from_secs(60),
                        refused: false,
                    },
                );
            }
        }

        assert!(
            throttler
                .hit("newcomer", Throttle::new(5, Duration::from_secs(30)))
                .allowed
        );

        let windows = shard.windows.lock();
        assert!(
            !windows.contains_key("elapsed"),
            "a shard far from full still drops what elapsed"
        );
        assert!(windows.contains_key("live"));
        assert!(windows.contains_key("newcomer"));
    }

    #[test]
    fn a_refusal_tells_the_wait_of_the_bucket_s_own_window() {
        let throttler = InMemoryThrottlerStore::new();

        assert!(
            throttler
                .hit("k", Throttle::new(1, Duration::from_secs(60)))
                .allowed
        );
        std::thread::sleep(Duration::from_millis(2));
        let refused = throttler.hit("k", Throttle::new(1, Duration::from_millis(1)));

        assert!(
            !refused.allowed,
            "the bucket opened under a minute still counts"
        );
        assert!(
            refused.retry_after > Duration::from_secs(1),
            "the wait is what is left of the bucket's own minute, not of the caller's millisecond: {:?}",
            refused.retry_after,
        );
    }

    #[test]
    fn a_bucket_that_refused_survives_eviction_whatever_limit_opened_it() {
        let throttler = InMemoryThrottlerStore::new();
        let lenient = Throttle::new(100, Duration::from_secs(60));
        let strict = Throttle::new(1, Duration::from_secs(60));

        assert!(throttler.hit("victim", lenient).allowed);
        assert!(!throttler.hit("victim", strict).allowed);

        let shard = throttler.shard("victim");
        let mut same_shard = (0..)
            .map(|i| format!("fill{i}"))
            .filter(|key| std::ptr::eq(throttler.shard(key), shard));
        while shard.windows.lock().len() < MAX_KEYS_PER_SHARD {
            let key = same_shard.next().expect("an endless supply of keys");
            assert!(throttler.hit(&key, lenient).allowed);
        }
        let newcomer = same_shard.next().expect("an endless supply of keys");
        let _ = throttler.hit(&newcomer, lenient);

        assert!(
            shard.windows.lock().contains_key("victim"),
            "a bucket that refused a caller is never evicted, whatever limit opened it",
        );
        assert!(
            !throttler.hit("victim", strict).allowed,
            "the refusal still stands"
        );
    }

    #[test]
    fn a_bucket_reopened_takes_the_handed_window_and_forgets_its_refusal() {
        let throttler = InMemoryThrottlerStore::new();
        let shard = throttler.shard("k");
        // Off the sweep's turn, which would drop the elapsed bucket before its hit reopens it.
        shard.hits.store(1, Ordering::Relaxed);
        shard.windows.lock().insert(
            "k".to_owned(),
            Window {
                start: Instant::now() - Duration::from_secs(2),
                count: 5,
                window: Duration::from_secs(1),
                refused: true,
            },
        );
        let minute = Throttle::new(1, Duration::from_secs(60));

        assert!(
            throttler.hit("k", minute).allowed,
            "the elapsed window reopened"
        );
        {
            let windows = shard.windows.lock();
            let bucket = windows.get("k").expect("the bucket stays");
            assert!(!bucket.refused, "a refusal lasts its own window alone");
            assert_eq!(bucket.window, Duration::from_secs(60));
            assert_eq!(bucket.count, 1);
        }
        let refused = throttler.hit("k", minute);
        assert!(!refused.allowed);
        assert!(
            refused.retry_after > Duration::from_secs(1),
            "the wait is the reopened minute's: {:?}",
            refused.retry_after,
        );
    }

    #[test]
    fn resets_after_the_window_elapses() {
        let throttler = InMemoryThrottlerStore::new();
        let limit = Throttle::new(1, Duration::from_secs(60));

        assert!(throttler.hit("k", limit).allowed);
        assert!(!throttler.hit("k", limit).allowed, "second hit denied");
        {
            let mut windows = throttler.shard("k").windows.lock();
            windows.get_mut("k").expect("counted").start -= Duration::from_secs(60);
        }
        assert!(
            throttler.hit("k", limit).allowed,
            "window reset, hit allowed"
        );
    }
}
