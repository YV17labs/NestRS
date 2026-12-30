//! [`advisory_lock`] and [`try_advisory_lock`] — a name one transaction holds at a time.

use aws_lc_rs::digest::{SHA256, digest};
use nest_rs_database::__private::{Statement, UnitTurn};

use crate::error::RepoError;

/// Hold `name` until the transaction running here ends, once no other holds it: for what no row
/// stands for, an import, a report, a table built again.
///
/// One transaction holds a name at a time, until it ends, or the [`atomic`](fn@nest_rs_database::atomic)
/// block the name was taken in is undone; the one that holds it may take it again. A wait past the
/// statement's bound is [`QueryCanceled`](RepoError::QueryCanceled). No row is read and no rule asked,
/// and a unit that runs without a transaction takes one in an `atomic`.
///
/// A name is the database's: two apps on one share it, so it says whose it is where they would meet.
/// PostgreSQL holds the number that the first eight bytes of its SHA-256 are, which a session of
/// `psql` takes by `pg_advisory_xact_lock(('x' || left(encode(sha256('import:7'), 'hex'),
/// 16))::bit(64)::bigint)`.
///
/// ```
/// use nest_rs_orm::__private::{RepoError, advisory_lock};
///
/// # async fn import(source: i64) -> Result<(), RepoError> {
/// advisory_lock(&format!("import:{source}")).await?;
/// // What no two imports of this source do at once.
/// # Ok(())
/// # }
/// ```
pub async fn advisory_lock(name: &str) -> Result<(), RepoError> {
    Box::pin(held(name, true)).await.map(drop)
}

/// The same where no other transaction holds `name`, and whether that is so: it never waits.
///
/// ```
/// use nest_rs_orm::__private::{RepoError, try_advisory_lock};
///
/// # async fn reindex() -> Result<(), RepoError> {
/// if !try_advisory_lock("reindex").await? {
///     // Another does it.
///     return Ok(());
/// }
/// # Ok(())
/// # }
/// ```
pub async fn try_advisory_lock(name: &str) -> Result<bool, RepoError> {
    Box::pin(held(name, false)).await
}

async fn held(name: &str, waits: bool) -> Result<bool, RepoError> {
    let lock = Statement::advisory_lock(number(name), waits);
    let mut turn = UnitTurn::to_lock().await?;
    let answered = turn.lease().await?.run(&lock).await?;
    Ok(answered == 1)
}

/// The first eight bytes of its SHA-256: a name a client chooses meets no other's by a number its
/// author looked for.
fn number(name: &str) -> i64 {
    let digest = digest(&SHA256, name.as_bytes());
    let first = digest.as_ref().iter().take(8);
    first
        .fold(0, |number, byte| number << 8 | u64::from(*byte))
        .cast_signed()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As SQL finds it: `('x' || left(encode(sha256('import:7'), 'hex'), 16))::bit(64)::bigint`.
    #[test]
    fn a_name_has_the_number_sql_gives_it() {
        assert_eq!(number("import:7"), 1592211714605275923);
    }
}
