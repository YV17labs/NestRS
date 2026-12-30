//! Covers `src/advisory_lock.rs`: who holds a name, and until when.

use std::time::Duration;

use nest_rs_database::__private::DatabaseConfig;
use nest_rs_database::{TransactionPolicy, atomic};
use nest_rs_orm::__private::{RepoError, advisory_lock, try_advisory_lock};

use crate::blog::{Failed, For, unit, unit_under};
use crate::lab::Lab;
use crate::repo_chunks::pool_of;

const NAME: &str = "import:7";

/// Whether another unit is given `name` now.
async fn given(lab: &Lab, name: &str) -> bool {
    let tried = unit(lab.pool(), For::Job, try_advisory_lock(name)).await;
    tried.expect("an answer")
}

#[tokio::test]
async fn a_name_is_held_until_its_transaction_ends() {
    let lab = Lab::new().await;
    // Its sessions stay open once a unit gives them back.
    let pool = lab.pool();
    for (waits, kept) in [(true, true), (true, false), (false, true), (false, false)] {
        let done = unit(pool.clone(), For::Job, async {
            // Given again to the one that holds it, however it asks.
            for waits in [waits, true, false] {
                match waits {
                    true => advisory_lock(NAME).await?,
                    false => assert!(try_advisory_lock(NAME).await?),
                }
            }
            assert!(!given(&lab, NAME).await);
            assert!(given(&lab, "import:8").await, "another name");
            match kept {
                true => Ok(()),
                false => Err(RepoError::NotFound),
            }
        });
        assert_eq!(done.await.is_ok(), kept);
        assert!(given(&lab, NAME).await, "waited {waits}, kept {kept}");
    }
}

#[tokio::test]
async fn a_name_is_given_back_with_its_atomic() {
    let lab = Lab::new().await;
    let kept = unit(lab.pool(), For::Job, async {
        let undone = atomic(async {
            advisory_lock(NAME).await?;
            assert!(!given(&lab, NAME).await);
            Err::<(), _>(RepoError::NotFound)
        });
        assert!(undone.await.is_err());
        assert!(given(&lab, NAME).await, "undone");
        atomic(advisory_lock(NAME)).await?;
        assert!(!given(&lab, NAME).await, "kept");
        Ok(())
    });
    kept.await.expect("a unit that goes on");
}

#[tokio::test]
async fn a_name_held_is_waited_for_until_the_statements_bound() {
    let lab = Lab::new().await;
    let kept = unit(lab.pool(), For::Job, async {
        advisory_lock(NAME).await?;
        let bounded = DatabaseConfig {
            statement_timeout: Duration::from_secs(1),
            ..DatabaseConfig::default()
        };
        let other = unit(pool_of(&lab, bounded), For::Job, advisory_lock(NAME)).await;
        assert!(
            matches!(other, Err(Failed::Repo(RepoError::QueryCanceled(_)))),
            "{other:?}"
        );
        Ok(())
    });
    kept.await.expect("its holder");
}

/// The pool would lend its connection to the next, the name with it.
#[tokio::test]
async fn a_name_is_refused_to_a_unit_that_runs_without_a_transaction() {
    const REFUSED: &str = "a lock needs a transaction, and this unit runs without one: put the read \
                           and its write in `atomic`";
    let lab = Lab::new().await;
    let kept = unit_under(TransactionPolicy::Pool, lab.pool(), For::Job, async {
        let tried = try_advisory_lock(NAME).await.map(drop);
        for refused in [tried, advisory_lock(NAME).await] {
            assert_eq!(refused.expect_err("no transaction").to_string(), REFUSED);
        }
        atomic(async {
            advisory_lock(NAME).await?;
            assert!(!given(&lab, NAME).await);
            Ok(())
        })
        .await
    });
    kept.await.expect("a name, in a block of its own");
    assert!(given(&lab, NAME).await);
}
