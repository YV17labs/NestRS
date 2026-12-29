//! Covers `src/unit_of_work.rs`, `src/unit_transaction.rs`, `src/unit_pool.rs` and
//! `src/unit_turn.rs`: what a unit of work keeps, on a real server.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, DatabaseUnitOfWork, EngineError, Entity as _, ErrorClass,
    InstalledSavepoint, Pooler, Statement, UnitTurn, with_executor,
};
use nest_rs_database::{
    AtomicError, ExecutorScope, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec,
    after_commit, atomic, current_executor, run_unit,
};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::{condition, entity};
use nest_rs_testing::{CapturedEvent, EphemeralDatabase, LogCapture, wait_for, wait_until};
use tokio::time::timeout;

use crate::harness::{LONG, asked, count, execute, notes, pool, said};

const MESSAGE: Unit =
    nest_rs_core::__private::declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message");

const fn insert(text: &'static str) -> Statement {
    Statement::write("INSERT", Some("notes"), text)
}

const INSERT: Statement = insert("INSERT INTO notes DEFAULT VALUES");
const TAKEN: Statement = insert("INSERT INTO notes VALUES (1000)");
/// What waits for as long as [`given_up`] keeps it.
const WAIT: Statement = Statement::read("SELECT", None, "SELECT pg_advisory_xact_lock_shared(7)");
const WAIT_TO_FAIL: Statement = Statement::read(
    "SELECT",
    None,
    "SELECT 1 / count(*) FILTER (WHERE false) FROM pg_advisory_xact_lock_shared(7)",
);
const WAIT_TO_INSERT: Statement =
    insert("INSERT INTO notes SELECT 77 FROM pg_advisory_xact_lock_shared(7)");

#[derive(Debug)]
enum Failed {
    #[expect(dead_code, reason = "printed where a unit fails")]
    Engine(EngineError),
    Atomic(AtomicError),
    Unit(UnhonouredError),
    Asked,
}

impl From<EngineError> for Failed {
    fn from(met: EngineError) -> Self {
        Self::Engine(met)
    }
}

impl From<AtomicError> for Failed {
    fn from(met: AtomicError) -> Self {
        Self::Atomic(met)
    }
}

/// `body` in a unit of work on `pool`, as an edge runs one.
async fn unit<T: Send>(
    pool: &DatabasePool,
    policy: TransactionPolicy,
    body: impl Future<Output = Result<T, Failed>> + Send,
) -> Result<T, Failed> {
    let binding: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(pool.clone()));
    let spec = UnitSpec::new(MESSAGE, ExecutorScope::Request, policy);
    run_unit(Some(&binding), spec, body, Result::is_ok, |why| {
        Err(Failed::Unit(why))
    })
    .await
}

use TransactionPolicy::{PerUnit, Pool};

async fn read(statement: &Statement) -> Result<u64, EngineError> {
    let mut turn = UnitTurn::to_read().await?;
    turn.lease().await?.run(statement).await
}

async fn write(statement: &Statement) -> Result<u64, EngineError> {
    let mut turn = UnitTurn::to_write().await?;
    let wrote = turn.lease().await?.run(statement).await?;
    turn.keep();
    Ok(wrote)
}

/// How many notes a session beside the unit's reads.
async fn kept(pool: &DatabasePool) -> u64 {
    count(&mut pool.lease().await.expect("a connection")).await
}

/// Give up on `work` as the server keeps a statement of it waiting, which may then go on.
async fn given_up(database: &EphemeralDatabase, work: impl Future) {
    const WAITING: &str = "(SELECT count(*) FROM pg_stat_activity \
                            WHERE datname = current_database() AND wait_event = 'advisory')";
    const HOLD: Statement = Statement::read("SELECT", None, "SELECT pg_advisory_lock(7)");
    const LET_GO: Statement = Statement::read("SELECT", None, "SELECT pg_advisory_unlock(7)");
    let beside = pool(database.url());
    let mut holder = beside.lease().await.expect("a connection");
    holder.run(&HOLD).await.expect("no other holds it");
    tokio::select! {
        biased;
        _ = work => panic!("nothing lets it go on"),
        () = wait_for(LONG, || async { asked(database, WAITING).await == 1 }) => {}
    }
    holder.run(&LET_GO).await.expect("it holds it");
}

#[tokio::test]
async fn a_unit_opens_its_transaction_at_its_first_statement_and_keeps_what_succeeds() {
    let database = notes().await;
    let (pool, logs, mut past) = (pool(database.url()), LogCapture::install(), 0);

    for policy in [PerUnit, Pool] {
        let idle = unit(&pool, policy, atomic(async { Ok::<_, Failed>(()) }));
        idle.await.expect("nothing to keep");
        let failed = unit(&pool, policy, async { Err::<(), _>(Failed::Asked) });
        assert!(matches!(failed.await, Err(Failed::Asked)));
    }
    assert_eq!(
        said(&logs, &mut past),
        [""; 0],
        "a unit asking nothing sends nothing"
    );

    unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        assert_eq!(kept(&pool).await, 0, "no other session reads it yet");
        Ok(())
    })
    .await
    .expect("it is kept");
    assert_eq!(
        said(&logs, &mut past),
        ["BEGIN", "INSERT notes", "SELECT notes", "COMMIT"]
    );

    let failed = unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        Err::<(), _>(Failed::Asked)
    });
    assert!(matches!(failed.await, Err(Failed::Asked)));
    assert_eq!(
        said(&logs, &mut past),
        ["BEGIN", "INSERT notes", "ROLLBACK"]
    );
    assert_eq!(kept(&pool).await, 1);
}

#[tokio::test]
async fn an_atomic_block_rolls_back_alone_at_every_depth() {
    let database = notes().await;
    let (pool, logs, mut past) = (pool(database.url()), LogCapture::install(), 0);

    unit(&pool, PerUnit, async {
        write(&TAKEN).await?;
        let refused = atomic(async { Ok::<_, Failed>(write(&TAKEN).await?) }).await;
        assert!(matches!(refused, Err(Failed::Engine(_))));
        atomic(async {
            write(&INSERT).await?;
            let undone = atomic(async {
                write(&INSERT).await?;
                Err::<(), _>(Failed::Asked)
            });
            assert!(matches!(undone.await, Err(Failed::Asked)));
            write(&INSERT).await?;
            Ok::<_, Failed>(())
        })
        .await?;
        atomic(async { Ok::<_, Failed>(()) }).await
    })
    .await
    .expect("the unit goes on past a block it answered for");
    assert_eq!(
        said(&logs, &mut past),
        [
            "BEGIN",
            "INSERT notes",
            "SAVEPOINT",
            "INSERT notes",
            "ROLLBACK TO",
            "SAVEPOINT",
            "INSERT notes",
            "SAVEPOINT",
            "INSERT notes",
            "ROLLBACK TO",
            "INSERT notes",
            "RELEASE",
            "COMMIT",
        ],
        "a block that asks nothing sends nothing",
    );
    assert_eq!(kept(&pool).await, 3);
}

#[tokio::test]
async fn a_unit_reporting_success_over_a_refusal_keeps_nothing() {
    let database = notes().await;
    let (pool, logs) = (pool(database.url()), LogCapture::install());

    let swallowed = unit(&pool, PerUnit, async {
        write(&TAKEN).await?;
        write(&TAKEN).await.expect_err("the same key");
        Ok(())
    });
    let Err(Failed::Unit(why)) = swallowed.await else {
        panic!("a swallowed refusal keeps nothing")
    };
    assert!(!why.retryable);

    // The same inside a block: the block answers for it, and its unit goes on.
    unit(&pool, PerUnit, async {
        write(&TAKEN).await?;
        let swallowed = atomic(async {
            write(&TAKEN).await.expect_err("the same key");
            Ok::<_, Failed>(())
        });
        let Err(Failed::Atomic(AtomicError::Poisoned { retryable: false })) = swallowed.await
        else {
            panic!("a block answers for what it swallowed")
        };
        Ok(())
    })
    .await
    .expect("its unit goes on");
    assert_eq!(kept(&pool).await, 1);

    // A refusal made before anything was sent weighs the same.
    let refused = unit(&pool, PerUnit, async {
        drop(UnitTurn::to_write().await?);
        assert_eq!(read(&INSERT).await?, 1, "what is asked next still runs");
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    let refused = unit(&pool, PerUnit, async {
        drop(UnitTurn::to_write().await?);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(kept(&pool).await, 1);
    for (times, outcome, said) in [
        (
            2,
            "rollback_and_fail",
            "a statement inside this transaction failed, was refused or was dropped, but the \
             boundary reported success; nothing it wrote could be committed",
        ),
        (
            1,
            "fail",
            "a statement failed before this boundary could open its transaction, but the \
             boundary reported success; nothing it meant to write was written",
        ),
    ] {
        let lines = logs.find(ORM, said);
        assert_eq!(lines.len(), times);
        for line in lines {
            let told = ["transport", "outcome", "retryable"].map(|field| line.field(field));
            let told = told.each_ref().map(Option::as_deref);
            assert_eq!(told, [Some("ws"), Some(outcome), Some("false")]);
        }
    }
}

#[tokio::test]
async fn a_read_given_up_on_leaves_its_unit_whole_and_a_write_does_not() {
    let database = notes().await;
    let pool = pool(database.url());

    unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        given_up(&database, read(&WAIT)).await;
        write(&INSERT).await?;
        Ok(())
    })
    .await
    .expect("a read writes nothing");
    assert_eq!(kept(&pool).await, 2);

    let cut = unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        given_up(&database, write(&WAIT_TO_INSERT)).await;
        Ok(())
    });
    let Err(Failed::Unit(why)) = cut.await else {
        panic!("no one knows what it wrote")
    };
    assert!(!why.retryable);
    assert_eq!(kept(&pool).await, 2);

    unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        let block = atomic(async {
            given_up(&database, write(&WAIT_TO_INSERT)).await;
            Err::<(), _>(Failed::Asked)
        });
        assert!(matches!(block.await, Err(Failed::Asked)));
        Ok(())
    })
    .await
    .expect("the block rolled back alone");
    assert_eq!(kept(&pool).await, 3);
}

#[tokio::test]
async fn a_read_given_up_on_that_fails_undoes_what_it_ran_in_and_no_more() {
    let database = notes().await;
    let (pool, logs) = (pool(database.url()), LogCapture::install());

    let cut = unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        given_up(&database, read(&WAIT_TO_FAIL)).await;
        Ok(())
    });
    let Err(Failed::Unit(why)) = cut.await else {
        panic!("the server undid what it wrote")
    };
    assert!(!why.retryable);
    assert_eq!(kept(&pool).await, 0);
    let failed = |line: &CapturedEvent| {
        line.field("error")
            .is_some_and(|error| error.contains("22012"))
    };
    let failed = logs.find(ORM, "statement").into_iter().filter(failed);
    assert_eq!(failed.count(), 1, "said as any statement that fails");

    unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        let block = atomic(async {
            write(&INSERT).await?;
            given_up(&database, read(&WAIT_TO_FAIL)).await;
            Ok::<_, Failed>(())
        });
        let block = block.await;
        assert!(
            matches!(
                block,
                Err(Failed::Atomic(AtomicError::Poisoned { retryable: false }))
            ),
            "{block:?}"
        );
        write(&INSERT).await?;
        Ok(())
    })
    .await
    .expect("the block rolled back alone");
    assert_eq!(kept(&pool).await, 2);
}

#[tokio::test]
async fn an_attempt_cut_mid_statement_is_rolled_back_and_the_next_one_commits() {
    let database = notes().await;
    let pool = pool(database.url());

    unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        for cut in [true, false] {
            let attempt = InstalledSavepoint::open().expect("a transaction");
            let mut work = Box::pin(async {
                write(&INSERT).await?;
                let last = if cut { WAIT_TO_INSERT } else { INSERT };
                write(&last).await
            });
            let entered = &attempt;
            let work = std::future::poll_fn(move |cx| entered.enter(|| work.as_mut().poll(cx)));
            if cut {
                given_up(&database, work).await;
            } else {
                work.await?;
            }
            attempt.settle(!cut).await?;
        }
        Ok(())
    })
    .await
    .expect("the cut attempt rolled back alone");
    assert_eq!(kept(&pool).await, 3);
}

#[tokio::test]
async fn a_block_dropped_open_leaves_what_it_sits_in_able_only_to_roll_back() {
    let database = notes().await;
    let (pool, logs) = (pool(database.url()), LogCapture::install());
    let open = || {
        let block = atomic(async {
            write(&INSERT).await?;
            read(&WAIT).await?;
            Ok::<_, Failed>(())
        });
        given_up(&database, block)
    };

    let abandoned = unit(&pool, PerUnit, async {
        open().await;
        Ok(())
    });
    assert!(matches!(abandoned.await, Err(Failed::Unit(why)) if !why.retryable));

    unit(&pool, PerUnit, async {
        // One cut before it asked anything leaves nothing.
        let idle = atomic(std::future::pending::<Result<(), Failed>>());
        let cut = timeout(Duration::from_millis(10), idle).await;
        cut.map(drop).expect_err("it is cut");
        write(&INSERT).await?;
        let around = atomic(async {
            open().await;
            Ok::<_, Failed>(())
        });
        assert!(matches!(
            around.await,
            Err(Failed::Atomic(AtomicError::Poisoned { retryable: false }))
        ));
        Ok(())
    })
    .await
    .expect("the unit commits what it wrote beside them");
    assert_eq!(kept(&pool).await, 1);
    for said in [
        "atomic block abandoned before it settled; its unit cannot commit",
        "atomic block abandoned before it settled; the block it is nested in can only roll back",
    ] {
        logs.expect_one(ORM, said);
    }
}

#[tokio::test]
async fn work_held_for_the_commit_runs_after_it_and_only_then() {
    let database = notes().await;
    let (pool, logs) = (pool(database.url()), LogCapture::install());
    let ran = Arc::new(Mutex::new(Vec::new()));
    let later = |name: &'static str| {
        let (ran, pool) = (Arc::clone(&ran), pool.clone());
        after_commit(async move {
            let kept = kept(&pool).await;
            ran.lock().expect("unpoisoned").push((name, kept));
        })
    };

    unit(&pool, PerUnit, async {
        later("unit").await;
        write(&INSERT).await?;
        atomic(async {
            later("block").await;
            atomic(async {
                later("nested").await;
                Ok::<_, Failed>(write(&INSERT).await?)
            })
            .await
        })
        .await?;
        let undone = atomic(async {
            later("undone").await;
            atomic(async {
                later("undone with it").await;
                Ok::<_, Failed>(())
            })
            .await?;
            Err::<(), _>(Failed::Asked)
        });
        assert!(matches!(undone.await, Err(Failed::Asked)));
        assert!(ran.lock().expect("unpoisoned").is_empty());
        Ok(())
    })
    .await
    .expect("it commits");
    assert_eq!(
        *ran.lock().expect("unpoisoned"),
        [("unit", 2), ("block", 2), ("nested", 2)]
    );

    let alone = unit(&pool, PerUnit, async {
        later("alone").await;
        Ok(())
    });
    alone.await.expect("nothing was sent, and nothing failed");
    let failed = unit(&pool, PerUnit, async {
        atomic(async {
            later("failed").await;
            Ok::<_, Failed>(())
        })
        .await?;
        Err::<(), _>(Failed::Asked)
    });
    assert!(matches!(failed.await, Err(Failed::Asked)));
    let ran = ran.lock().expect("unpoisoned");
    assert_eq!(ran[3..], [("alone", 2)]);
    let said = "after-commit work discarded: the boundary committed nothing";
    let said = logs.find(ORM, said);
    let discarded = said.iter().map(|line| line.field("discarded"));
    let discarded: Vec<_> = discarded.collect();
    assert_eq!(discarded, [Some("2".to_owned()), Some("1".to_owned())]);
}

#[tokio::test]
async fn a_handle_outliving_its_unit_keeps_nothing() {
    let database = notes().await;
    let (pool, logs) = (pool(database.url()), LogCapture::install());
    // A unit is answered before its transaction ended: its line is waited for.
    let told = async |said: &str, times: usize| {
        wait_until(Duration::from_secs(5), || {
            logs.find(ORM, said).len() >= times
        })
        .await;
        let told = logs.find(ORM, said).into_iter().map(|line| {
            let outcome = line.field("outcome").expect("what became of it");
            (line.field("opened").as_deref() == Some("true"), outcome)
        });
        let mut told: Vec<(bool, String)> = told.collect();
        told.sort();
        told
    };
    // Whether it asked anything, and whether it failed.
    let cases = [(false, false), (true, true), (true, false)];
    let said = cases.map(|(asked, failed)| {
        let outcome = if failed {
            "rollback"
        } else {
            "rollback_and_fail"
        };
        (asked, outcome.to_owned())
    });
    let mut escaped = None;
    for (asked, failed) in cases {
        let outlived = unit(&pool, PerUnit, async {
            if asked {
                write(&INSERT).await?;
            }
            escaped = current_executor();
            if failed { Err(Failed::Asked) } else { Ok(()) }
        });
        match outlived.await {
            Err(Failed::Asked) => assert!(failed),
            Err(Failed::Unit(why)) => assert!(!failed && !why.retryable),
            other => panic!("nothing says what it kept: {other:?}"),
        }
    }
    let own = "executor escaped into a spawned task";
    assert_eq!(told(own, 3).await, said);
    let escaped = escaped.expect("the unit's");
    let late = with_executor(escaped.clone(), write(&INSERT)).await;
    let late = late.expect_err("its unit has settled");
    assert_eq!(late.class(), ErrorClass::NoUnit);
    // What it is given to hold from then on never runs, and is not lost in silence.
    let late = after_commit(async { panic!("its unit committed nothing") });
    with_executor(escaped, late).await;
    logs.expect_one(
        ORM,
        "after-commit work registered on a boundary that has already settled; it will not run",
    );
    assert_eq!(kept(&pool).await, 0);

    let blocks = || async {
        for (asked, failed) in cases {
            let mut escaped = None;
            let outlived = atomic(async {
                if asked {
                    write(&INSERT).await?;
                }
                escaped = current_executor();
                if failed { Err(Failed::Asked) } else { Ok(()) }
            });
            assert!(matches!(
                outlived.await,
                Err(Failed::Atomic(AtomicError::Escaped))
            ));
            drop(escaped);
        }
    };
    let around = unit(&pool, PerUnit, async {
        blocks().await;
        write(&INSERT).await?;
        Ok(())
    });
    around.await.expect("each block is undone alone");
    let block = "atomic block's executor escaped into a task that outlived it";
    assert_eq!(told(block, 3).await, said);
    let on_the_pool = unit(&pool, Pool, async {
        blocks().await;
        Ok(())
    });
    on_the_pool.await.expect("each block is undone alone");
    let twice = said.each_ref().map(|one| [one.clone(), one.clone()]);
    let own = told(own, 6).await;
    assert_eq!(own, twice.concat(), "a block's own transaction");
    assert_eq!(kept(&pool).await, 1);
}

#[tokio::test]
async fn on_the_pool_each_statement_is_its_own_and_a_block_a_transaction() {
    let database = notes().await;
    let (pool, logs, mut past) = (pool(database.url()), LogCapture::install(), 0);
    let ran = Arc::new(AtomicBool::new(false));

    let failed = unit(&pool, Pool, async {
        write(&INSERT).await?;
        // One that asks nothing sends nothing, and what it held runs as it settles.
        let held = Arc::clone(&ran);
        atomic(async {
            after_commit(async move { held.store(true, Ordering::Relaxed) }).await;
            assert!(!ran.load(Ordering::Relaxed));
            Ok::<_, Failed>(())
        })
        .await?;
        assert!(ran.load(Ordering::Relaxed));
        let block = atomic(async {
            write(&INSERT).await?;
            Err::<(), _>(Failed::Asked)
        });
        assert!(matches!(block.await, Err(Failed::Asked)));
        atomic(async {
            write(&INSERT).await?;
            Ok::<_, Failed>(())
        })
        .await?;
        Err::<(), _>(Failed::Asked)
    });
    assert!(matches!(failed.await, Err(Failed::Asked)));
    assert_eq!(
        said(&logs, &mut past),
        [
            "INSERT notes",
            "BEGIN",
            "INSERT notes",
            "ROLLBACK",
            "BEGIN",
            "INSERT notes",
            "COMMIT",
        ]
    );
    assert_eq!(kept(&pool).await, 2);
}

#[tokio::test]
async fn a_conflict_met_at_the_commit_or_before_it_may_be_run_again() {
    const SERIALIZABLE: Statement =
        Statement::read("SET", None, "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE");
    let database = notes().await;
    execute(&database, "INSERT INTO notes VALUES (1), (2)").await;
    let pool = pool(database.url());
    let met = AtomicUsize::new(0);
    let both = tokio::sync::Barrier::new(2);
    let skewed = |other: Statement| {
        let (pool, met, both) = (&pool, &met, &both);
        async move {
            let ended = unit(pool, PerUnit, async {
                read(&SERIALIZABLE).await?;
                read(&crate::harness::NOTES).await?;
                both.wait().await;
                write(&other).await?;
                both.wait().await;
                Ok(())
            });
            if let Err(failed) = ended.await {
                assert!(matches!(failed, Failed::Unit(why) if why.retryable));
                met.fetch_add(1, Ordering::Relaxed);
            }
        }
    };
    let skews = async {
        tokio::join!(
            skewed(insert("INSERT INTO notes SELECT max(id) + 10 FROM notes")),
            skewed(insert("INSERT INTO notes SELECT max(id) + 20 FROM notes")),
        )
    };
    let ended = timeout(Duration::from_secs(20), skews).await;
    ended.expect("neither is left waiting for the other");
    assert_eq!(met.load(Ordering::Relaxed), 1, "one of the two starts over");
}

#[expect(dead_code, reason = "no row of it is read")]
#[entity(table = "notes")]
struct Note {
    id: i32,
}

/// Nothing a read did can stand, so its unit is worth another run where its commit is lost; but a
/// `SELECT` may call what writes, and SQL written out is no such read.
#[tokio::test]
async fn a_unit_is_in_doubt_over_a_read_only_where_its_sql_may_write() {
    const END: &str = "(SELECT count(pg_terminate_backend(pid, 5000)) FROM pg_stat_activity \
                        WHERE datname = current_database() AND state = 'idle in transaction')";
    let database = notes().await;
    // Behind a pooler, whose word for a session that ended says nothing of its commit.
    let pool = DatabasePool::new(&DatabaseConfig {
        url: database.url().into(),
        pooler: Some(Pooler::Transaction),
        ..DatabaseConfig::default()
    });
    let pool = pool.expect("a URL it takes");
    for (condition, in_doubt) in [
        (Note::id.gte(10), false),
        (condition!("nextval('notes_id_seq') > 0"), true),
    ] {
        let select = Repo::<Note>::unscoped().filter(condition);
        let ended = unit(&pool, PerUnit, async {
            let mut turn = UnitTurn::to_read().await?;
            let statement = select
                .statement()
                .expect("everyone's rows ask for no caller");
            turn.lease().await?.answered(statement, Note::read).await?;
            assert_eq!(asked(&database, END).await, 1);
            Ok(())
        });
        let why = match ended.await {
            Err(Failed::Unit(why)) => why,
            ended => panic!("its session ended before its commit: {ended:?}"),
        };
        assert_eq!(why == UnhonouredError::IN_DOUBT, in_doubt);
        assert_eq!(why.retryable, !in_doubt);
    }
}

#[tokio::test]
async fn a_unit_dropped_leaves_nothing_and_gives_its_place_back() {
    let database = notes().await;
    let logs = LogCapture::install();
    let one = DatabaseConfig {
        url: database.url().into(),
        max_connections: 1,
        ..DatabaseConfig::default()
    };
    let pool = DatabasePool::new(&one).expect("a URL it takes");
    let cut = unit(&pool, PerUnit, async {
        write(&INSERT).await?;
        after_commit(async { panic!("its unit committed nothing") }).await;
        read(&WAIT).await?;
        Ok(())
    });
    given_up(&database, cut).await;
    assert_eq!(kept(&pool).await, 0, "read in the only place there is");
    logs.expect_one(
        ORM,
        "transaction abandoned without settling; its locks are held until the abandoned \
         statement drains",
    );
    logs.expect_one(
        ORM,
        "after-commit work discarded: the boundary committed nothing",
    );
}
