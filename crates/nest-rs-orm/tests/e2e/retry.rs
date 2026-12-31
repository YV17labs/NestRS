//! Covers `src/retry.rs`: what is run again, what is not, and what an attempt leaves behind it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{DatabaseConfig, DatabasePool};
use nest_rs_database::{AtomicError, TransactionPolicy, UnhonouredError, after_commit, atomic};
use nest_rs_orm::__private::{Repo, RepoError, retry_on_conflict};
use nest_rs_testing::LogCapture;
use tokio::sync::{Barrier, Mutex};

use crate::BLOG;
use crate::blog::{Failed, For, Post, unit, unit_under};
use crate::lab::{Lab, database_of, run};
use crate::relay::Relay;
use crate::repo_chunks::WAITS_FOR_A_LOCK;

const POLICIES: [TransactionPolicy; 2] = [TransactionPolicy::Pool, TransactionPolicy::PerUnit];

/// One whose sessions from here on open with `set`.
pub(crate) async fn lab_with(set: &str) -> Lab {
    let mut lab = Lab::holding(BLOG).await;
    let database = database_of(lab.url());
    lab.execute(&format!(r#"ALTER DATABASE "{database}" SET {set}"#))
        .await;
    lab
}

const TOLD_SOON: &str = "deadlock_timeout = '20ms'";

async fn title(id: i64, title: &str) -> Result<(), RepoError> {
    let post = Repo::<Post>::unscoped().update(id);
    post.set(Post::title, title).await.map(drop)
}

#[tokio::test]
async fn a_deadlock_is_run_again() {
    for policy in POLICIES {
        let mut lab = lab_with(TOLD_SOON).await;
        let (both, runs, heard) = (Barrier::new(2), AtomicUsize::new(0), counter());
        // Each has written one of the two rows before it asks for the other.
        let crossing = |before: i64, first: i64, then: i64| {
            let (both, runs, heard) = (&both, &runs, &heard);
            unit_under(policy, lab.pool(), For::Job, async move {
                title(before, "Before").await?;
                let mut ran = 0;
                retry_on_conflict(|| {
                    ran += 1;
                    let first_run = ran == 1;
                    async move {
                        runs.fetch_add(1, Ordering::Relaxed);
                        let heard = Arc::clone(heard);
                        after_commit(async move {
                            heard.fetch_add(1, Ordering::Relaxed);
                        })
                        .await;
                        title(first, "Crossed").await?;
                        if first_run {
                            both.wait().await;
                        }
                        title(then, "Crossed").await
                    }
                })
                .await
            })
        };
        let done = tokio::try_join!(crossing(120, 100, 110), crossing(130, 110, 100));
        done.expect("both of them");
        assert_eq!(runs.load(Ordering::Relaxed), 3, "{policy:?}");
        // What the attempt undone held for the commit is dropped with it.
        assert_eq!(heard.load(Ordering::Relaxed), 2, "{policy:?}");
        let stands = "(SELECT array_agg(title ORDER BY id) FROM post
            WHERE id IN (100, 110, 120, 130)) = '{Crossed,Crossed,Before,Before}'";
        assert!(lab.is(stands).await, "{policy:?}");
    }
}

fn counter() -> Arc<AtomicUsize> {
    Arc::new(AtomicUsize::new(0))
}

/// Meet a deadlock, the transaction running here being the one told of it: the other waits first,
/// for a minute.
async fn deadlock(lab: &Mutex<Lab>) -> Result<(), RepoError> {
    let mut lab = lab.lock().await;
    let mut other = lab.session().await;
    let first = "BEGIN; SET LOCAL deadlock_timeout = '1min';
        SELECT 1 FROM post WHERE id = 110 FOR UPDATE";
    run(&mut other, first).await;
    title(100, "Undone").await?;
    tokio::spawn(async move {
        run(
            &mut other,
            "SELECT 1 FROM post WHERE id = 100 FOR UPDATE; ROLLBACK",
        )
        .await;
    });
    lab.until_true(WAITS_FOR_A_LOCK).await;
    title(110, "Undone").await
}

/// An app's own failure, which says nothing of what it met.
#[derive(Debug)]
struct Hidden;

impl From<AtomicError> for Hidden {
    fn from(_: AtomicError) -> Self {
        Self
    }
}

impl From<RepoError> for Hidden {
    fn from(_: RepoError) -> Self {
        Self
    }
}

/// Hold `$work`, run in a unit of each policy, to be run `$times`, and answer the last.
macro_rules! runs {
    ($times:literal, |$ran:ident, $lab:ident| $work:expr) => {{
        let mut last = Vec::new();
        for policy in POLICIES {
            let $lab = &Mutex::new(lab_with(TOLD_SOON).await);
            let (pool, mut runs) = ($lab.lock().await.pool(), 0);
            let done = unit_under(policy, pool, For::Job, async {
                Ok(retry_on_conflict(|| {
                    runs += 1;
                    let $ran = runs;
                    $work
                })
                .await)
            });
            last.push(done.await.expect("a unit that goes on"));
            assert_eq!(runs, $times, "{policy:?}");
            let undone = "EXISTS (SELECT FROM post WHERE title = 'Undone')";
            assert!(!$lab.lock().await.is(undone).await, "{policy:?}");
        }
        last
    }};
}

/// The block nobody reads the error of tells its conflict all the same.
#[tokio::test]
async fn a_conflict_is_run_again_whatever_the_work_says_of_it() {
    let nested = runs!(2, |ran, lab| async move {
        atomic(async {
            match ran {
                1 => atomic(deadlock(lab)).await,
                _ => Ok(()),
            }
        })
        .await
    });
    assert!(nested.iter().all(Result::is_ok));
    let hidden = runs!(2, |ran, lab| async move {
        match ran {
            1 => Ok(deadlock(lab).await?),
            _ => Ok::<_, Hidden>(()),
        }
    });
    assert!(hidden.iter().all(Result::is_ok));
    let told = runs!(2, |ran, lab| async move {
        if ran == 1 {
            anyhow::ensure!(deadlock(lab).await.is_ok(), "no order");
        }
        Ok::<_, anyhow::Error>(())
    });
    assert!(told.iter().all(Result::is_ok));
    let swallowed = runs!(2, |ran, lab| async move {
        if ran == 1 {
            assert!(deadlock(lab).await.is_err());
            // Its transaction takes no more, which says nothing else of why.
            assert!(title(120, "Undone").await.is_err());
        }
        Ok::<_, RepoError>(())
    });
    assert!(swallowed.iter().all(Result::is_ok));
}

#[tokio::test]
async fn what_met_no_other_transaction_is_run_once() {
    let refused = runs!(1, |_ran, _lab| async move {
        let post = Repo::<Post>::unscoped().update(100);
        post.set(Post::slug, "p110").await?;
        Ok::<_, Hidden>(())
    });
    assert!(refused.iter().all(Result::is_err));
    // It went on past the one it met, which its block undid.
    let past = runs!(1, |_ran, lab| async move {
        assert!(atomic(deadlock(lab)).await.is_err());
        atomic(async {
            title(120, "Undone").await?;
            Err::<(), _>(Hidden)
        })
        .await
    });
    assert!(past.iter().all(Result::is_err));
    let kept = runs!(1, |_ran, lab| async move {
        assert!(atomic(deadlock(lab)).await.is_err());
        title(120, "Kept").await
    });
    assert!(kept.iter().all(Result::is_ok));
}

#[tokio::test]
async fn a_conflict_met_three_times_is_answered_and_each_says_its_line() {
    let logs = LogCapture::install();
    let lab = &Mutex::new(lab_with(TOLD_SOON).await);
    let (pool, mut runs) = (lab.lock().await.pool(), 0);
    let done = unit(pool, For::Job, async {
        retry_on_conflict(|| {
            runs += 1;
            deadlock(lab)
        })
        .await
    });
    let met = done.await;
    assert!(
        matches!(met, Err(Failed::Repo(RepoError::SerializationFailure(_)))),
        "{met:?}"
    );
    assert_eq!(runs, 3);
    let retrying = logs.find(ORM, "transaction conflict — retrying");
    let exhausted = logs.find(ORM, "transaction conflict — retry budget exhausted");
    assert_eq!((retrying.len(), exhausted.len()), (2, 1));
    for (line, attempt) in retrying.iter().chain(&exhausted).zip(["1", "2", "3"]) {
        assert_eq!(line.field("attempt").as_deref(), Some(attempt));
        assert_eq!(line.field("attempts").as_deref(), Some("3"));
        let error = line.field("error").expect("what it met");
        assert!(error.contains("40P01"), "{error}");
        assert_eq!(line.level, "warn");
    }
}

#[tokio::test]
async fn a_conflict_met_by_the_commit_of_a_block_of_its_own_is_run_again() {
    let mut lab = lab_with("default_transaction_isolation = 'serializable'").await;
    let mut other = lab.session().await;
    let (pool, mut runs) = (lab.pool(), 0);
    let (other, run_by) = (&Mutex::new(&mut other), counter());
    let done = unit_under(TransactionPolicy::Pool, pool, For::Job, async {
        retry_on_conflict(|| {
            runs += 1;
            let (first, run_by) = (runs == 1, &run_by);
            async move {
                // Each reads both rows, and writes the one the other does not.
                let both = Post::id.is_in([100, 110]);
                Repo::<Post>::unscoped().filter(both).all().await?;
                title(100, "Ours").await?;
                if first {
                    let theirs = "BEGIN; SELECT title FROM post WHERE id IN (100, 110);
                        UPDATE post SET title = 'Theirs' WHERE id = 110; COMMIT";
                    run(*other.lock().await, theirs).await;
                }
                run_by.fetch_add(1, Ordering::Relaxed);
                Ok::<_, RepoError>(())
            }
        })
        .await
    });
    done.await.expect("the second");
    // Each came to its end: the first was refused as it was committed.
    assert_eq!(run_by.load(Ordering::Relaxed), 2);
    assert_eq!(runs, 2);
    let stands = "(SELECT array_agg(title ORDER BY id) FROM post WHERE id IN (100, 110))
        = '{Ours,Theirs}'";
    assert!(lab.is(stands).await);
}

/// A post given the title `Conflict` meets another transaction, as the server says it, and one
/// written stays in its `COMMIT` until the gate opens.
const GATED: &str = "CREATE TABLE gate (n int); INSERT INTO gate VALUES (1);
    CREATE FUNCTION met() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
        IF NEW.title = 'Conflict' THEN RAISE 'met' USING ERRCODE = '40001'; END IF;
        RETURN NEW;
    END $$;
    CREATE TRIGGER met BEFORE UPDATE ON post FOR EACH ROW EXECUTE FUNCTION met();
    CREATE FUNCTION gated() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
        WHILE EXISTS (SELECT FROM public.gate) LOOP PERFORM pg_sleep(0.02); END LOOP;
        RETURN NULL;
    END $$;
    CREATE CONSTRAINT TRIGGER gated AFTER UPDATE ON post DEFERRABLE INITIALLY DEFERRED
        FOR EACH ROW EXECUTE FUNCTION gated()";

/// A conflict met in a block of its own, and gone past.
async fn gone_past() {
    let met = atomic(title(110, "Conflict")).await;
    assert!(
        matches!(met, Err(RepoError::SerializationFailure(_))),
        "{met:?}"
    );
}

/// What it wrote may stand, whatever it met before.
#[tokio::test]
async fn a_commit_nothing_answers_is_never_run_again() {
    for past in [false, true] {
        let mut lab = Lab::holding(BLOG).await;
        lab.execute(GATED).await;
        let relay = Relay::start(lab.url()).await;
        let pool = DatabasePool::new(&DatabaseConfig {
            url: relay.url().into(),
            max_connections: 1,
            ..DatabaseConfig::default()
        });
        let pool = pool.expect("a URL it takes");
        let mut runs = 0;
        let done = unit_under(TransactionPolicy::Pool, pool, For::Job, async {
            retry_on_conflict(|| {
                runs += 1;
                async move {
                    title(100, "Landed").await?;
                    if past {
                        gone_past().await;
                    }
                    Ok::<_, RepoError>(())
                }
            })
            .await
        });
        let cut = async {
            lab.until_true(
                "EXISTS (SELECT FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event = 'PgSleep')",
            )
            .await;
            relay.cut();
        };
        let (done, ()) = tokio::join!(done, cut);
        let Err(Failed::Unit(why)) = done else {
            panic!("nothing answered: {done:?}");
        };
        assert_eq!(why, UnhonouredError::IN_DOUBT);
        assert_eq!(runs, 1);
        lab.execute("DELETE FROM gate").await;
        lab.until_true("(SELECT title FROM post WHERE id = 100) = 'Landed'")
            .await;
    }
}

/// A conflict gone past is not why it is refused: neither by its `COMMIT` nor by a statement.
#[tokio::test]
async fn what_is_refused_after_a_conflict_gone_past_is_run_once() {
    for policy in POLICIES {
        let mut lab = Lab::holding(BLOG).await;
        lab.execute(GATED).await;
        lab.execute(
            "DELETE FROM gate;
             ALTER TABLE post ADD FOREIGN KEY (org_id) REFERENCES author DEFERRABLE INITIALLY DEFERRED",
        )
        .await;
        for at_commit in [false, true] {
            let mut runs = 0;
            let done = unit_under(policy, lab.pool(), For::Job, async {
                Ok(retry_on_conflict(|| {
                    runs += 1;
                    async move {
                        let post = Repo::<Post>::unscoped().update(100);
                        if at_commit {
                            post.set(Post::org_id, 999).await?;
                            gone_past().await;
                            return Ok(());
                        }
                        gone_past().await;
                        post.set(Post::slug, "p110").await.map(drop)
                    }
                })
                .await)
            });
            let done = done.await;
            assert_eq!(runs, 1, "{policy:?}, at the commit: {at_commit}, {done:?}");
            match (at_commit, policy) {
                // Its unit commits, not the attempt.
                (true, TransactionPolicy::PerUnit) => assert!(done.is_err(), "{done:?}"),
                (true, _) => assert!(
                    matches!(done, Ok(Err(RepoError::ForeignKeyViolation(_)))),
                    "{done:?}"
                ),
                (false, _) => assert!(
                    matches!(done, Ok(Err(RepoError::UniqueViolation(_)))),
                    "{done:?}"
                ),
            }
        }
    }
}
