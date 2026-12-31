//! Covers `src/pool.rs`: an idle connection is asked before it is lent, a dial outlives the
//! caller it was for, no more are open than the most, each leaves with a goodbye, and a close
//! ends every wait.

use std::time::Duration;

use futures_util::FutureExt as _;
use nest_rs_core::{Correlation, SHUTDOWN_SETTLE_TIMEOUT, with_request_scope};
use nest_rs_database::__private::target::DATABASE;
use nest_rs_database::__private::{DatabaseConfig, DatabasePool, ErrorClass, Lease};
use nest_rs_testing::LogCapture;
use tokio::task::JoinHandle;

use crate::postgres_peer::{Login, PostgresPeer, Refusal, pool_on};
use nest_rs_testing::__private::StillClock;

/// How long a login takes here.
const LOGIN: Duration = Duration::from_millis(60);
/// The timeout a caller sets on its own, shorter than a login.
const PATIENCE: Duration = Duration::from_millis(40);
const UNHEARD: &str = "database connection not opened, its caller gone";
const STILL_OUT: &str = "pool closed with connections still checked out";

async fn lease(pool: &DatabasePool) -> Lease {
    pool.lease().await.expect("a connection")
}

/// A caller of `pool` on a task of its own, and the class it is refused with.
fn calling(pool: &DatabasePool) -> JoinHandle<Option<ErrorClass>> {
    let pool = pool.clone();
    tokio::spawn(async move { pool.lease().await.err().map(|met| met.class()) })
}

fn pool_of(peer: &PostgresPeer, max_connections: u32) -> DatabasePool {
    pool_on(DatabaseConfig {
        max_connections,
        ..peer.config()
    })
}

fn goodbyes(peer: &PostgresPeer) -> usize {
    let heard = peer.heard();
    heard
        .iter()
        .filter(|heard| heard.tags.contains(&'X'))
        .count()
}

#[tokio::test]
async fn an_idle_connection_is_asked_after_a_second_and_replaced_where_it_is_silent() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    pool.prove().await.expect("it answers");
    let asked = || {
        peer.heard()[0]
            .tags
            .iter()
            .filter(|tag| **tag == 'S')
            .count()
    };
    let lent = pool.lease().now_or_never();
    drop(lent.expect("no task to wait for").expect("a connection"));
    assert_eq!((asked(), peer.accepted()), (0, 1), "the boot's, as it is");

    clock.advance(Duration::from_secs(1)).await;
    drop(lease(&pool).await);
    assert_eq!((asked(), peer.accepted()), (1, 1));

    peer.script(|script| script.answers_sync = false);
    clock.advance(Duration::from_secs(1)).await;
    let calling = calling(&pool);
    clock.until(|| asked() == 2).await;
    clock.advance(Duration::from_millis(1_010)).await;
    assert_eq!(calling.await.expect("it ran"), None);
    assert_eq!(peer.accepted(), 2);
}

/// Callers that give up before a login ends: each leaves its dial to the pool, which holds a place
/// for it, so no more are open than the most and the next caller finds what it opened.
#[tokio::test]
async fn a_dial_goes_on_for_the_pool_once_its_caller_is_gone() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login_after = LOGIN);
    let pool = pool_of(&peer, 2);
    let observed = nest_rs_core::__private::observed_pools().remove(0);
    let now = || {
        let held = observed.connections().expect("it is open");
        (held.idle(), held.used(), held.pending())
    };
    for dialled in [1, 2, 2] {
        let gone = calling(&pool);
        clock
            .until(|| peer.heard().len() == dialled && now().2 == Some(1))
            .await;
        gone.abort();
        assert!(gone.await.is_err(), "its caller gave up");
        assert_eq!(now(), (0, dialled as u64, Some(0)));
    }

    let waiting = calling(&pool);
    clock.advance_until(|| now().0 == 2).await;
    assert_eq!(waiting.await.expect("it waited"), None);
    let (first, second) = (lease(&pool).await, lease(&pool).await);
    assert_eq!((now(), peer.accepted()), ((0, 2, Some(0)), 2));
    let heard = peer.heard();
    assert_eq!(heard[0].startup, heard[1].startup, "whoever asked");
    drop((first, second));
}

/// An idle connection its caller gave up on as it was asked whether it still answers.
#[tokio::test]
async fn an_idle_connection_whose_caller_is_gone_as_it_is_asked_stays_the_pools() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = pool_of(&peer, 1);
    drop(lease(&pool).await);
    clock.advance(Duration::from_secs(1)).await;
    let gone = calling(&pool);
    clock.until(|| peer.heard()[0].tags.contains(&'S')).await;
    gone.abort();
    assert!(gone.await.is_err(), "its caller gave up");
    drop(lease(&pool).await);
    assert_eq!(peer.accepted(), 1, "the one that was asked");
}

/// Callers of `pool`, each in a unit of its own, that give up on it after `PATIENCE`.
fn impatient(pool: &DatabasePool, callers: usize) -> Vec<JoinHandle<bool>> {
    let calling = |_| {
        let pool = pool.clone();
        let lease = async move { tokio::time::timeout(PATIENCE, pool.lease()).await.is_err() };
        tokio::spawn(with_request_scope(
            None,
            Correlation::minted(Some("user-7")),
            lease,
        ))
    };
    (0..callers).map(calling).collect()
}

/// A dial is never made again for a caller that is gone, and says once why it was refused.
#[tokio::test]
async fn a_refusal_nobody_hears_is_said_once() {
    let logs = LogCapture::install();
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    peer.script(|script| {
        script.login_after = LOGIN;
        script.login = Login::Refused(Refusal::fatal("57P03", "starting up"));
    });
    let pool = pool_of(&peer, 2);
    let callers = impatient(&pool, 50);
    clock.until(|| peer.heard().len() == 2).await;
    for caller in callers {
        assert!(clock.elapse(caller).await.expect("it ran"), "it gave up");
    }
    let said = || logs.find(DATABASE, UNHEARD);
    clock.advance_until(|| said().len() == 2).await;
    clock.pass(Duration::from_secs(11)).await;
    assert_eq!((said().len(), peer.accepted()), (2, 2), "one a place");
    let line = &said()[0];
    assert_eq!(line.level, "warn");
    let of = (&line.trace_id, &line.span_id, &line.actor_id);
    assert_eq!(of, (&None, &None, &None), "the pool's own, no caller's");
    let why = line.field("error").expect("why");
    assert!(why.contains("57P03"), "{why}");
}

/// A server that answers nobody: callers that wait their whole time, then 400 that do not, over
/// two connect timeouts.
#[tokio::test]
async fn a_server_that_hangs_is_dialled_once_a_place_and_a_second_and_its_callers_alone_told() {
    let logs = LogCapture::install();
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login = Login::Silent);
    let pool = pool_of(&peer, 2);
    let patient = [calling(&pool), calling(&pool)];
    clock.until(|| peer.heard().len() == 2).await;
    for caller in patient {
        let met = clock.elapse(caller).await.expect("it ran");
        assert_eq!(met, Some(ErrorClass::Unanswered));
    }
    for _ in 0..40 {
        let callers = impatient(&pool, 10);
        clock.pass(Duration::from_millis(500)).await;
        for caller in callers {
            assert!(caller.await.expect("it ran"), "it gave up");
        }
    }
    clock.pass(Duration::from_secs(10)).await;
    let dialled = peer.accepted() - 2;
    assert!((2..=2 * 20).contains(&dialled), "{dialled}");
    logs.expect_none(DATABASE, UNHEARD);
}

/// Dials whose callers are gone hold every place, and the server is back: each goes a second after
/// its caller, never at the connect timeout.
#[tokio::test]
async fn a_server_that_hung_is_dialled_anew_a_second_after_its_callers_are_gone() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login = Login::Silent);
    let pool = pool_of(&peer, 2);
    let gone = impatient(&pool, 2);
    clock.until(|| peer.heard().len() == 2).await;
    for caller in gone {
        assert!(clock.elapse(caller).await.expect("it ran"), "it gave up");
    }
    peer.script(|script| script.login = Login::Taken);
    let next = calling(&pool);
    clock.pass(Duration::from_millis(900)).await;
    assert_eq!(peer.accepted(), 2, "a login may still end");
    clock.advance(Duration::from_millis(110)).await;
    clock.until(|| peer.accepted() == 3).await;
    assert_eq!(next.await.expect("it ran"), None);
}

/// A dial whose caller is gone ends with the pool.
#[tokio::test]
async fn a_close_ends_a_dial_nobody_waits_for() {
    let logs = LogCapture::install();
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.login = Login::Silent);
    let pool = peer.pool();
    let gone = calling(&pool);
    clock.until(|| peer.heard().len() == 1).await;
    gone.abort();
    assert!(gone.await.is_err(), "its caller gave up");
    // The clock is still: a close that waited for the dial would never end.
    pool.close().await;
    logs.expect_none(DATABASE, UNHEARD);
    logs.expect_none(DATABASE, STILL_OUT);
}

#[tokio::test]
async fn no_more_are_open_than_the_most_and_a_caller_waits_no_longer_than_its_timeout() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = pool_of(&peer, 2);
    let observed = nest_rs_core::__private::observed_pools().remove(0);
    assert_eq!(observed.name(), format!("{}/app", peer.endpoint()));
    let now = || {
        let held = observed.connections().expect("it is open");
        assert_eq!((held.max(), held.idle_min()), (2, 0));
        (held.idle(), held.used(), held.pending())
    };

    let (first, second) = (lease(&pool).await, lease(&pool).await);
    drop(first);
    assert_eq!(now(), (1, 1, Some(0)));
    let first = lease(&pool).await;
    let waiting = calling(&pool);
    clock.until(|| now() == (0, 2, Some(1))).await;
    drop(first);
    assert_eq!(waiting.await.expect("it waited"), None, "the first's");

    let first = lease(&pool).await;
    let exhausted = calling(&pool);
    let waited = clock.advance_until(|| exhausted.is_finished()).await;
    assert!(
        waited >= Duration::from_secs(10) && waited < Duration::from_millis(10_010),
        "{waited:?}"
    );
    let met = exhausted.await.expect("it waited");
    assert_eq!(met, Some(ErrorClass::Exhausted));
    assert_eq!((observed.timeouts(), peer.accepted()), (1, 2));
    drop((first, second));
}

#[tokio::test]
async fn a_caller_the_server_refuses_takes_the_connection_another_gives_back() {
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let held = lease(&pool).await;
    peer.script(|script| script.login = Login::Refused(Refusal::fatal("53300", "too many")));
    let calling = calling(&pool);
    nest_rs_testing::wait_until(Duration::from_secs(10), || peer.accepted() > 1).await;
    drop(held);
    assert_eq!(calling.await.expect("it ran"), None);
}

#[tokio::test]
async fn a_connection_unused_or_open_for_long_enough_leaves_with_a_goodbye() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let (first, second) = (lease(&pool).await, lease(&pool).await);
    drop(first);
    drop(second);
    clock.advance(Duration::from_secs(10 * 60)).await;
    // The one used last is lent, and the other leaves as it comes back.
    drop(lease(&pool).await);
    clock.until(|| goodbyes(&peer) == 1).await;
    assert!(peer.heard()[0].tags.contains(&'X'));

    clock.advance(Duration::from_secs(20 * 60)).await;
    drop(lease(&pool).await);
    clock.until(|| goodbyes(&peer) == 2).await;
}

/// The clock is still, so a close that waited for anything but the last lease would
/// never end.
#[tokio::test]
async fn a_close_waits_for_what_is_lent_then_says_every_goodbye() {
    let logs = LogCapture::install();
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let (idle, lent) = (lease(&pool).await, lease(&pool).await);
    drop(idle);
    let closing = tokio::spawn({
        let pool = pool.clone();
        async move { pool.close().await }
    });
    clock.until(|| goodbyes(&peer) == 1).await;
    assert_eq!(
        calling(&pool).await.expect("it ran"),
        Some(ErrorClass::Closed)
    );
    assert!(!closing.is_finished(), "one is still lent");
    drop(lent);
    closing.await.expect("it ran");
    clock.until(|| goodbyes(&peer) == 2).await;
    logs.expect_none(DATABASE, STILL_OUT);
    pool.close().await;
}

#[tokio::test]
async fn a_connection_still_lent_past_the_settle_is_said_and_held_no_longer() {
    let logs = LogCapture::install();
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let _held = lease(&pool).await;
    let closing = tokio::spawn(async move { pool.close().await });
    let waited = clock.advance_until(|| closing.is_finished()).await;
    assert!(
        waited >= SHUTDOWN_SETTLE_TIMEOUT && waited < SHUTDOWN_SETTLE_TIMEOUT * 2,
        "{waited:?}"
    );
    let said = logs.expect_one(DATABASE, STILL_OUT);
    assert_eq!(said.level, "warn");
    assert_eq!(said.field("checked_out").as_deref(), Some("1"));
}

/// One waiting for a place, one whose connection is being asked, and one whose dial is
/// refused and tried again: each hears `Closed` at once, and none dials after.
#[tokio::test]
async fn a_close_ends_every_wait_and_no_dial_starts_after_it() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let pool = pool_of(&peer, 3);
    let (idle, _held) = (lease(&pool).await, lease(&pool).await);
    drop(idle);
    clock.advance(Duration::from_secs(1)).await;
    peer.script(|script| {
        script.answers_sync = false;
        script.login = Login::Refused(Refusal::fatal("57P03", "starting up"));
    });
    let asking = calling(&pool);
    clock.until(|| peer.heard()[0].tags.contains(&'S')).await;
    let dialling = calling(&pool);
    clock.until(|| peer.accepted() == 3).await;
    let waiting = calling(&pool);
    tokio::task::yield_now().await;

    let closing = tokio::spawn(async move { pool.close().await });
    for caller in [asking, dialling, waiting] {
        assert_eq!(caller.await.expect("it ran"), Some(ErrorClass::Closed));
    }
    let dialled = peer.accepted();
    clock.advance(Duration::from_secs(10)).await;
    closing.await.expect("it ran");
    assert_eq!(peer.accepted(), dialled);
}
