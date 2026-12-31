//! What the running unit's caller may read of the rows it reached by another action.

use std::collections::HashSet;
use std::future::Future;

use nest_rs_authz::__private::{asked_row, is_undecided, key_of};
use nest_rs_authz::{Ability, Action, current_ability};
use nest_rs_database::__private::{AskedRow, withheld_rows};
use sea_orm::sea_query::{Condition, IntoValueTuple};
use sea_orm::{
    EntityTrait, Iterable, PrimaryKeyToColumn, PrimaryKeyTrait, QueryFilter, QuerySelect,
};

use crate::error::RepoError;
use crate::repo::{Repo, ability_scope, pk_condition};

/// How many rows one statement asks of.
const ROWS_ASKED: usize = 500;

/// Keeps for the unit's replies which of `rows`, which a statement held to `action` answered, its
/// caller may not read.
///
/// A statement held to `Read` found every row it answers readable. One held to another action says
/// nothing of it, so the rows whose own columns leave it to the database are asked by their keys,
/// but those of an entity without one, which no statement can name.
pub(crate) fn kept_for_replies<E: EntityTrait>(
    action: Action,
    rows: &[E::Model],
) -> impl Future<Output = Result<(), RepoError>> + Send + use<E> {
    let unit = current_ability().zip(withheld_rows());
    let asked = match &unit {
        Some((ability, withheld)) if matches!(action, Action::Read | Action::Manage) => {
            if !withheld.is_empty() {
                for row in rows {
                    withheld.keep(asked_row::<E>(ability, key_of::<E>(row)), true);
                }
            }
            Vec::new()
        }
        Some((ability, _)) => left_to_the_database::<E>(ability, rows),
        None => Vec::new(),
    };
    async move {
        let Some((ability, withheld)) = unit else {
            return Ok(());
        };
        for (rows, keys) in asked {
            let readable: HashSet<_> = E::find()
                .select_only()
                .columns(E::PrimaryKey::iter().map(PrimaryKeyToColumn::into_column))
                .filter(ability_scope::<E>(Action::Read))
                .filter(keys)
                .into_tuple::<<E::PrimaryKey as PrimaryKeyTrait>::ValueType>()
                .all(&Repo::<E>::conn()?)
                .await?
                .into_iter()
                .map(|key| asked_row::<E>(&ability, key.into_value_tuple()))
                .collect();
            for row in rows {
                let found = readable.contains(&row);
                withheld.keep(row, found);
            }
        }
        Ok(())
    }
}

/// Those of `rows` whose own columns do not say who reads them, [`ROWS_ASKED`] at a time, beside
/// the condition naming them by their keys.
fn left_to_the_database<E: EntityTrait>(
    ability: &Ability,
    rows: &[E::Model],
) -> Vec<(Vec<AskedRow>, Condition)> {
    if E::PrimaryKey::iter().next().is_none() {
        return Vec::new();
    }
    let undecided = rows.iter().filter(|row| is_undecided::<E>(ability, row));
    let undecided: Vec<_> = undecided.collect();
    let asked = undecided.chunks(ROWS_ASKED).map(|rows| {
        let keys = rows.iter().map(|row| pk_condition::<E>(row));
        let rows = rows
            .iter()
            .map(|row| asked_row::<E>(ability, key_of::<E>(row)));
        (rows.collect(), keys.fold(Condition::any(), Condition::add))
    });
    asked.collect()
}
