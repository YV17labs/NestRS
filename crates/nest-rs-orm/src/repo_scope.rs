//! [`RepoScope`] — whose rows a statement of `Repo` reaches, read off the unit it runs in.

use std::any::TypeId;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use nest_rs_authz::__private::{
    pinned_columns, read_by_each, reader, row_condition, visitors_read_unnamed, withheld_columns,
    written_rows,
};
use nest_rs_authz::{Ability, Action, current_ability};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    AskedColumns, Changeset, ColumnName, Criteria, EntityInfo, ErasedCondition, Reaches, Reference,
    RowFilter, Subquery, Value,
};
use nest_rs_database::{ExecutorScope, current_executor_scope};

use crate::error::RepoError;

/// Whose rows a statement reaches: every statement of `Repo` is written from one.
#[derive(Clone, Copy)]
pub(crate) enum RepoScope {
    /// Those its caller may reach by an action.
    Caller(Action),
    /// Everyone's, which `Repo::<Post>::unscoped()` says.
    Everyone,
}

impl RepoScope {
    /// The live rows of `entity` it reaches in the unit running here, of which its statement asks
    /// what each of `asked` does.
    pub(crate) fn filter<'a>(
        self,
        entity: &'static EntityInfo,
        asked: impl IntoIterator<Item = &'a Criteria>,
    ) -> Result<RowFilter, RepoError> {
        let asked = asked.into_iter();
        let asked = asked.fold(self.asked(), |all, one| all.asking(entity, one));
        self.reaching(entity, &asked)
    }

    /// What a statement of it asks of its caller before anything is said of it: one of everyone's
    /// rows asks what its selects of a caller's do.
    pub(crate) fn asked(self) -> AskedColumns {
        match self {
            Self::Caller(_) => AskedColumns::default(),
            Self::Everyone => AskedColumns::of_everyones(),
        }
    }

    /// Refuse the columns the selects in `row`, which an insert of `entity` gives, ask of a caller
    /// their grants withhold them from.
    pub(crate) fn inserting(entity: &'static EntityInfo, row: &Changeset) -> Result<(), RepoError> {
        refuse_withheld(&AskedColumns::of_everyones().and(entity, row))
    }

    /// Refuse the columns `sides`, and the union `asked` says of them, ask of a caller their grants
    /// withhold them from.
    pub(crate) fn uniting(sides: &[(bool, Subquery)], asked: &Criteria) -> Result<(), RepoError> {
        let every = AskedColumns::of_everyones();
        let sides = sides.iter().map(|(_, side)| side);
        refuse_withheld(&sides.fold(every, |all, side| all.of_side(side, asked)))
    }

    /// The same, its statement asking for the columns of `asked`.
    pub(crate) fn reaching(
        self,
        entity: &'static EntityInfo,
        asked: &AskedColumns,
    ) -> Result<RowFilter, RepoError> {
        refuse_withheld(asked)?;
        let Self::Caller(action) = self else {
            return Ok(RowFilter::unscoped());
        };
        let reached = RowFilter::scoped(reached(action, entity)?, readable());
        Ok(read_too(action, reached, entity, asked))
    }

    /// Of `columns` of `entity`, those its caller may not read, of which no answer tells what a row holds.
    pub(crate) fn withheld(
        self,
        entity: &'static EntityInfo,
        columns: &[ColumnName],
    ) -> Result<Vec<ColumnName>, RepoError> {
        let ability = match self {
            Self::Caller(_) => caller(entity)?,
            Self::Everyone => None,
        };
        let withheld = |ability: Arc<Ability>| withheld_columns(&ability, entity, columns);
        Ok(ability.map(withheld).unwrap_or_default())
    }

    /// The rows the same caller reaches by `action`.
    pub(crate) fn by(self, action: Action) -> Self {
        match self {
            Self::Caller(_) => Self::Caller(action),
            Self::Everyone => Self::Everyone,
        }
    }

    /// Those nobody reaches.
    pub(crate) fn nothing() -> RowFilter {
        RowFilter::scoped(ErasedCondition::never(), readable())
    }

    /// The live rows whoever they are, of which its caller is told those they may read.
    pub(crate) fn any(self) -> RowFilter {
        match self {
            Self::Caller(_) => RowFilter::scoped(ErasedCondition::always(), readable()),
            Self::Everyone => RowFilter::unscoped(),
        }
    }

    /// The live rows of `entity` a write of `columns` reaches in the unit running here, and what
    /// it may leave of them: none where its caller's rules open none. A column no grant of theirs
    /// permits is refused by its name.
    pub(crate) fn writing(
        self,
        entity: &'static EntityInfo,
        columns: &[ColumnName],
    ) -> Result<Option<RowFilter>, RepoError> {
        let Self::Caller(action) = self else {
            return Ok(Some(RowFilter::unscoped()));
        };
        let reached = match caller(entity)? {
            Some(ability) => written_rows(&ability, action, entity, columns, readable()),
            None => Ok(None),
        };
        let reached = reached
            .map_err(|columns| RepoError::forbidden(withholding(action, entity, &columns)))?;
        if reached.is_none() {
            denying_all_rows(action, entity);
        }
        let reached = reached.filter(|reached| !reached.is_never());
        Ok(reached.map(|reached| reached.by_each(readable_by_each)))
    }

    /// The rows of `entity` that `changes` may be written to, as [`writing`](Self::writing) says,
    /// of which its statement asks what `asked` does and what the changes are computed from. Refused
    /// where its values alone put a row out of its caller's scope: sent, it would meet the unique
    /// keys first, and tell of one held there. What does not fit its column is refused last.
    pub(crate) fn changing(
        self,
        entity: &'static EntityInfo,
        changes: &Changeset,
        asked: &Criteria,
    ) -> Result<Option<RowFilter>, RepoError> {
        let asked = self.asked().asking(entity, asked).and(entity, changes);
        refuse_withheld(&asked)?;
        let Self::Caller(action) = self else {
            changes.fits(entity)?;
            return Ok(Some(RowFilter::unscoped()));
        };
        let columns = changes.columns();
        let Some(reached) = self.writing(entity, &columns)? else {
            return Ok(None);
        };
        if reached.excludes(changes) {
            return Err(self.outside(entity, &columns));
        }
        let reached = read_too(action, reached, entity, &asked);
        if reached.is_never() {
            return Ok(None);
        }
        changes.fits(entity)?;
        Ok(Some(reached))
    }

    /// What the grants of its caller fill of a fresh row of `entity`: the columns marked for it,
    /// what they ask of any other being judged of the row and never written.
    pub(crate) fn pinned(self, entity: &'static EntityInfo) -> Vec<(ColumnName, Value)> {
        let Some(ability) = current_ability().filter(|_| matches!(self, Self::Caller(_))) else {
            return Vec::new();
        };
        let granted = |name| {
            let mut columns = entity.columns.iter();
            columns.any(|column| column.granted && column.name == name)
        };
        let mut pinned = pinned_columns(&ability, entity);
        pinned.retain(|(column, _)| granted(*column));
        pinned
    }

    /// Say that no row of `entity` is its caller's to write by this.
    pub(crate) fn barred(self, entity: &'static EntityInfo) {
        tracing::warn!(
            target: ORM,
            entity = %entity.table,
            action = self.action(),
            "access denied — no row of the entity is in the caller's scope",
        );
    }

    /// Say that the row of `entity` that `id` names, where a line may, stands out of its caller's
    /// reach: they are told that none does.
    pub(crate) fn unreached(self, entity: &'static EntityInfo, id: Option<String>) {
        tracing::warn!(
            target: ORM,
            entity = %entity.table,
            id,
            action = self.action(),
            "access denied — row outside the caller's scope",
        );
    }

    /// That an insert says nothing of `columns`, which its caller's grants fill, and that they
    /// hold them to no one value.
    pub(crate) fn undecided(
        self,
        entity: &'static EntityInfo,
        columns: &[ColumnName],
    ) -> RepoError {
        let columns = names(columns);
        tracing::warn!(
            target: ORM,
            entity = %entity.table,
            action = self.action(),
            columns = columns.join(","),
            hint = "a grant fills a column it holds to one value, `.when(Post::author_id.eq(id))`: \
                    where none does, or two hold it apart, the insert says which with `.set`",
            "access denied — a column the caller's grants leave undecided",
        );
        RepoError::forbidden(columns)
    }

    /// That a write of `columns` left a row where its caller's rules let none be, said by the
    /// columns they read and never by a value: its caller is told those they set alone.
    pub(crate) fn outside(self, entity: &'static EntityInfo, columns: &[ColumnName]) -> RepoError {
        let left = self.writing(entity, columns).ok().flatten();
        let read = left.map(|left| left.judged_by()).unwrap_or_default();
        let set: Vec<ColumnName> = columns
            .iter()
            .filter(|set| read.contains(set))
            .copied()
            .collect();
        macro_rules! warned {
            ($($hint:literal)?) => {
                tracing::warn!(
                    target: ORM,
                    entity = %entity.table,
                    action = self.action(),
                    columns = names(&read).join(","),
                    $(hint = $hint,)?
                    "access denied — the row as written is outside the caller's scope",
                )
            };
        }
        match self {
            Self::Caller(Action::Update) => warned!(
                "`.when` is asked of the row before and after an update: what to ask of the row \
                 before alone goes in `.from`, on a rule for `Update`"
            ),
            _ => warned!(),
        }
        RepoError::forbidden(names(&set))
    }

    /// That a write gives a row of `entity` the keys `missing`, which point to no row its caller may
    /// read. The operator is told of those whose row is live, which is said beside each.
    pub(crate) fn unknown(
        self,
        entity: &'static EntityInfo,
        missing: &[(Reference, bool)],
    ) -> RepoError {
        let mut columns: Vec<String> = Vec::new();
        for (key, stands) in missing {
            let column = key.column().to_string();
            if *stands {
                let target = key.target();
                let hint = key.reaches_none().then(|| {
                    format!(
                        "no rule of the caller's reads `{}`: grant `Read` on it in the \
                         `AbilityFactory`",
                        target.name
                    )
                });
                tracing::warn!(
                    target: ORM,
                    entity = %entity.table,
                    action = self.action(),
                    columns = column,
                    points_to = %target.table,
                    hint,
                    "access denied — a key the write gives points outside the caller's scope",
                );
            }
            if !columns.contains(&column) {
                columns.push(column);
            }
        }
        RepoError::UnknownReference { columns, row: None }
    }

    /// What it reaches rows by, as a line says it.
    fn action(self) -> Option<&'static str> {
        match self {
            Self::Caller(action) => Some(action.as_str()),
            Self::Everyone => None,
        }
    }
}

/// `columns` as the table names them.
fn names(columns: &[ColumnName]) -> Vec<String> {
    columns.iter().map(ToString::to_string).collect()
}

/// Refuse the columns of `asked` that a grant of the caller's to read leaves out: which rows a
/// statement answers, and in which order, tells what one holds. A job, which has none, is refused.
fn refuse_withheld(asked: &AskedColumns) -> Result<(), RepoError> {
    let mut withheld: Vec<String> = Vec::new();
    for (entity, columns) in asked.by_entity() {
        let Some(ability) = caller(entity)? else {
            return Ok(());
        };
        let columns = withheld_columns(&ability, entity, columns);
        if !columns.is_empty() {
            withheld.extend(withholding(Action::Read, entity, &columns));
        }
    }
    match withheld.is_empty() {
        true => Ok(()),
        false => Err(RepoError::forbidden(withheld)),
    }
}

/// Of the rows of `entity` that `action` has `reached`, those its caller may read too, where
/// `asked` asks for more of them than their key.
fn read_too(
    action: Action,
    reached: RowFilter,
    entity: &'static EntityInfo,
    asked: &AskedColumns,
) -> RowFilter {
    // What the wildcard asks of a row is what each action does.
    if matches!(action, Action::Read | Action::Manage) {
        return reached.readable();
    }
    if reached.is_never() || !asked.past_key(entity) {
        return reached;
    }
    reached.also(readable_rows(entity)).readable()
}

/// Say that a grant of the caller's withholds `columns` of `entity` from `action`, and name them.
fn withholding(action: Action, entity: &'static EntityInfo, columns: &[ColumnName]) -> Vec<String> {
    let columns = names(columns);
    tracing::warn!(
        target: ORM,
        entity = %entity.table,
        action = action.as_str(),
        columns = columns.join(","),
        "access denied — a column the caller's grants withhold",
    );
    columns
}

/// What a row of an entity a relation reaches is held to: what its caller may read.
fn readable() -> Reaches {
    Reaches {
        reader: current_ability().map(|ability| reader(&ability)),
        rows: readable_rows,
    }
}

fn readable_rows(entity: &'static EntityInfo) -> ErasedCondition {
    reached(Action::Read, entity).unwrap_or_else(|_| ErasedCondition::never())
}

/// The same, by each of their policies.
fn readable_by_each(entity: &'static EntityInfo) -> Vec<ErasedCondition> {
    let ability = caller(entity).ok().flatten();
    let each = ability.map(|ability| read_by_each(&ability, entity));
    each.unwrap_or_else(|| vec![ErasedCondition::never()])
}

/// What a job is called in the sentence that refuses it.
fn job() -> &'static str {
    #[cfg(feature = "seed")]
    if crate::seed::seeds() {
        return "a seeder";
    }
    "a job"
}

/// What the caller of the unit running here may do, none where nothing says who they are. A job
/// has none, and is refused.
fn caller(entity: &EntityInfo) -> Result<Option<Arc<Ability>>, RepoError> {
    let ability = current_ability();
    if ability.is_none() && current_executor_scope() == Some(ExecutorScope::Job) {
        let (job, name) = (job(), entity.name);
        return Err(RepoError::other(format!(
            "{job} works for no one, so nothing says which rows it reaches: ask \
             `Repo::<{name}>::unscoped()`, or run it under `with_ability`"
        )));
    }
    Ok(ability)
}

/// What a row of `entity` meets for the caller of the unit running here to reach it by
/// `action`: nothing does where no rule of theirs says so.
fn reached(action: Action, entity: &'static EntityInfo) -> Result<ErasedCondition, RepoError> {
    let held = caller(entity)?.and_then(|ability| row_condition(&ability, action, entity));
    Ok(held.unwrap_or_else(|| {
        denying_all_rows(action, entity);
        ErasedCondition::never()
    }))
}

/// What the lines below said already, each of an entity and an action.
static SAID: Mutex<Option<HashSet<(TypeId, Action)>>> = Mutex::new(None);

/// Say why every row of `entity` is out of reach, the first time in this process: an empty
/// answer reads as a bug of the app's own, and its caller is told nothing more.
fn denying_all_rows(action: Action, entity: &'static EntityInfo) {
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if !said.get_or_insert_default().insert((entity.id, action)) {
        return;
    }
    let scope = current_executor_scope().map(ExecutorScope::as_str);
    macro_rules! warned {
        ($hint:literal, $said:literal) => {
            tracing::warn!(
                target: ORM,
                entity = %entity.table,
                action = action.as_str(),
                scope,
                hint = $hint,
                $said,
            )
        };
    }
    if current_ability().is_some() {
        warned!(
            "a statement or a relation reaches it, and no rule of the `AbilityFactory` opens it: \
             grant it there, or read it in a unit that is no caller's",
            "no rule of the caller's opens the entity — denying all rows"
        );
    } else if visitors_read_unnamed() {
        warned!(
            "a visitor reads only inside the unit naming its read, #[public(Read, Entity)]: a \
             nested GraphQL field or a relation's batch names none and takes no posture, so read \
             it in that unit, or answer it to a caller a token backs",
            "a visitor's read outside the unit naming it — denying all rows"
        );
    } else {
        warned!(
            "bind #[use_guards(AuthnGuard, AuthzGuard)], and declare what this unit reads: \
             #[authorize(Read, Entity)], or #[public(Read, Entity)] where a caller with no \
             credential is admitted; a websocket connection hook declares none, so read it in a \
             message",
            "no ambient Ability outside a worker job — denying all rows"
        );
    }
}
