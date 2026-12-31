//! What the running unit's caller may read of the rows it reached by another action.

use std::collections::HashSet;
use std::future::Future;

use nest_rs_authz::__private::{ability_id, asked_row, is_undecided, key_of};
use nest_rs_authz::{Ability, Action, current_ability};
use nest_rs_database::__private::{AskedRow, withheld_rows};
use sea_orm::sea_query::Condition;
use sea_orm::{
    ColumnTrait, EntityTrait, Iterable, ModelTrait, PrimaryKeyToColumn, QueryFilter, Value,
};

use crate::error::RepoError;
use crate::repo::{Repo, ability_scope};

/// How many rows one statement asks of.
const ROWS_ASKED: usize = 500;

/// What the statement that answered a row says of who may read it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reached {
    /// It was held to the `Read` rules of the ability of this id.
    ToRead(u64),
    /// It was held to other rules, or wrote the row.
    Otherwise,
}

impl Reached {
    /// By a scope built here, of what the caller may `action`.
    pub(crate) fn to(action: Action) -> Self {
        match current_ability() {
            Some(ability) if matches!(action, Action::Read | Action::Manage) => {
                Self::ToRead(ability_id(&ability))
            }
            _ => Self::Otherwise,
        }
    }
}

/// Keeps for the unit's replies which of `rows`, `reached` by one statement, its caller may not
/// read.
///
/// A statement held to that caller's `Read` found every row it answers readable. Any other says
/// nothing of it, so the rows whose own columns leave it to the database are asked by their keys,
/// but those of an entity without one, which no statement can name.
pub(crate) fn kept_for_replies<E: EntityTrait>(
    reached: Reached,
    rows: &[E::Model],
) -> impl Future<Output = Result<(), RepoError>> + Send + use<E> {
    let unit = current_ability().zip(withheld_rows());
    let asked = match (&unit, reached) {
        (None, _) => Vec::new(),
        (Some((ability, withheld)), Reached::ToRead(by)) if by == ability_id(ability) => {
            if !withheld.is_empty() {
                for row in rows {
                    withheld.keep(asked_row::<E>(ability, key_of::<E>(row)), true);
                }
            }
            Vec::new()
        }
        (Some((ability, _)), _) => left_to_the_database::<E>(ability, rows),
    };
    async move {
        let Some((ability, withheld)) = unit else {
            return Ok(());
        };
        for (rows, keys) in asked {
            // Whole rows: the type a key is read back as is the model's to say.
            let readable = E::find()
                .filter(ability_scope::<E>(Action::Read))
                .filter(keys)
                .all(&Repo::<E>::conn()?)
                .await?;
            let readable: HashSet<_> = (readable.iter())
                .map(|row| asked_row::<E>(&ability, key_of::<E>(row)))
                .collect();
            for row in rows {
                let found = readable.contains(&row);
                withheld.keep(row, found);
            }
        }
        Ok(())
    }
}

/// Keeps for a reply whether its caller may read `row`, once the service that wrote it wrote all
/// it writes beside it.
///
/// A row that is stored no more is answered by no read, whoever asks: a "no" heard here for the
/// first time is asked again without the caller's rules, so that a service removing the row it
/// wrote answers it as `Repo` last found it, and is not undone.
pub async fn written_for_replies<E: EntityTrait>(row: &E::Model) -> Result<(), RepoError> {
    let Some((ability, withheld)) = current_ability().zip(withheld_rows()) else {
        return Ok(());
    };
    let asked = || asked_row::<E>(&ability, key_of::<E>(row));
    let refused = withheld.holds(&asked());
    kept_for_replies::<E>(Reached::Otherwise, std::slice::from_ref(row)).await?;
    if refused || !withheld.holds(&asked()) {
        return Ok(());
    }
    let stored = E::find().filter(key_condition::<E>(row));
    if stored.one(&Repo::<E>::conn()?).await?.is_none() {
        withheld.keep(asked(), true);
    }
    Ok(())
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
        let keys = rows.iter().map(|row| key_condition::<E>(row));
        let rows = rows
            .iter()
            .map(|row| asked_row::<E>(ability, key_of::<E>(row)));
        (rows.collect(), keys.fold(Condition::any(), Condition::add))
    });
    asked.collect()
}

/// The key of `row`, a text one without its trailing spaces too: a `char(n)` is read back padded,
/// and equals no text bound with its padding. The keys answered are compared whole.
fn key_condition<E: EntityTrait>(row: &E::Model) -> Condition {
    let columns = E::PrimaryKey::iter().map(PrimaryKeyToColumn::into_column);
    columns.fold(Condition::all(), |all, column| {
        let value = row.get(column);
        let padded = match &value {
            Value::String(Some(text)) => {
                Some(text.trim_end_matches(' ').to_owned()).filter(|bare| bare.len() < text.len())
            }
            _ => None,
        };
        let either = Condition::any()
            .add(column.eq(value))
            .add_option(padded.map(|bare| column.eq(bare)));
        all.add(either)
    })
}
