//! [`RowFilter`] — which rows of a table a statement reaches, and what it may leave of them.

use std::slice;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::criteria::NOT_ANSWERED;
use crate::entity::EntityInfo;
use crate::erased_condition::ErasedCondition;
use crate::expression::Expr;
use crate::statement::ReadFor;
use crate::value::{SqlType, Value};

/// Which rows of a table a statement reaches, and what those a write leaves meet: what every
/// function writing the name of one asks for, so that none is read, joined or written without it.
#[derive(Clone)]
pub struct RowFilter {
    pub(crate) own: ErasedCondition,
    /// What a row a write leaves meets, one for each policy of its caller: `own`, where nothing
    /// else is said.
    left: Option<Vec<ErasedCondition>>,
    /// What each of those policies lets them read, in their order.
    each: Option<ReachesByEach>,
    /// Whether it asks nothing of who writes.
    everyones: bool,
    /// Whether `own` holds them to what `reaches` says of them too.
    readable: bool,
    pub(crate) deleted: Deleted,
    pub(crate) reaches: Reaches,
}

/// What a caller may read of a table, beside being live: what a relation reaches of it is held to it.
#[derive(Clone, Copy, Debug)]
pub struct Reaches {
    /// Whose rules say it, by the id of their ability: none where rows are read whoever asks.
    pub reader: Option<u64>,
    /// What a row of it meets.
    pub rows: fn(&'static EntityInfo) -> ErasedCondition,
}

impl Reaches {
    /// For whom a row of `entity` is read, and what it meets for them to read it, where it does not
    /// say alone that they may.
    pub(crate) fn asks(
        self,
        entity: &'static EntityInfo,
        asked: bool,
    ) -> Option<(ReadFor, ErasedCondition)> {
        let (reader, readable) = (self.reader?, (self.rows)(entity));
        if readable.is_told() {
            return None;
        }
        let read = ReadFor {
            reader,
            columns: readable.columns(),
            asked,
            reaches: self,
        };
        Some((read, readable))
    }
}

/// The same, by each of their policies.
pub type ReachesByEach = fn(&'static EntityInfo) -> Vec<ErasedCondition>;

/// Which rows a soft delete stamped are reached.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deleted {
    Hidden,
    Reached,
    /// They alone.
    Alone,
}

impl Deleted {
    /// What it asks of when a row was deleted, where it asks something.
    pub(crate) fn asked(self) -> Option<&'static str> {
        match self {
            Self::Hidden => Some(" IS NULL"),
            Self::Reached => None,
            Self::Alone => Some(" IS NOT NULL"),
        }
    }
}

impl RowFilter {
    /// The live rows meeting `own`, those a relation reaches meeting what `reaches` says of
    /// their entity.
    pub fn scoped(own: ErasedCondition, reaches: Reaches) -> Self {
        Self {
            own,
            left: None,
            each: None,
            everyones: false,
            readable: false,
            deleted: Deleted::Hidden,
            reaches,
        }
    }

    /// The same rows, `own` holding them to what their caller may read too: no statement asks it of
    /// each again.
    pub fn readable(self) -> Self {
        Self {
            readable: true,
            ..self
        }
    }

    /// Those of `entity` a relation written here reaches.
    pub(crate) fn reached(entity: &'static EntityInfo, reaches: Reaches) -> Self {
        Self::scoped((reaches.rows)(entity), reaches).readable()
    }

    /// For whom the rows of `entity` it reaches are read, as [`Reaches::asks`] says.
    pub(crate) fn read_by(
        &self,
        entity: &'static EntityInfo,
    ) -> Option<(ReadFor, ErasedCondition)> {
        self.reaches.asks(entity, !self.readable)
    }

    /// The same of the ones a statement held to it locks, asked whatever it is: a write leaves another
    /// row, and one waited for was held to what the other tables said before.
    pub(crate) fn answered_to(
        &self,
        entity: &'static EntityInfo,
    ) -> Option<(ReadFor, ErasedCondition)> {
        self.reaches.asks(entity, true)
    }

    /// The same rows, those a write leaves meeting each of `left`, one a policy, and not what they
    /// are reached by.
    pub fn leaving(self, left: Vec<ErasedCondition>) -> Self {
        Self {
            left: Some(left),
            ..self
        }
    }

    /// The same rows, `each` saying what the policies of [`leaving`](Self::leaving) let their
    /// caller read, one by one.
    pub fn by_each(self, each: ReachesByEach) -> Self {
        Self {
            each: Some(each),
            ..self
        }
    }

    /// Of the same rows, those that meet `condition` too, [`leaving`](Self::leaving) alone saying what
    /// a write leaves of them. What they are held to already is asked once.
    pub fn also(mut self, condition: ErasedCondition) -> Self {
        let mut own = self.own.0.operands();
        for asked in condition.0.operands() {
            if !own.contains(&asked) {
                own.push(asked);
            }
        }
        self.own = ErasedCondition(Node::all(own));
        self
    }

    /// Every live row, whoever asks, those a relation reaches included.
    pub fn unscoped() -> Self {
        Self {
            everyones: true,
            ..Self::scoped(ErasedCondition::always(), LIVE_ALONE)
        }
    }

    /// Whether it asks nothing of who writes.
    pub(crate) fn is_everyones(&self) -> bool {
        self.everyones
    }

    /// The same rows, and the ones a soft delete stamped.
    pub fn with_deleted(self) -> Self {
        Self {
            deleted: Deleted::Reached,
            ..self
        }
    }

    /// Of the same rows, the ones a soft delete stamped alone.
    pub fn deleted_alone(self) -> Self {
        Self {
            deleted: Deleted::Alone,
            ..self
        }
    }

    /// Whether no row meets it.
    pub fn is_never(&self) -> bool {
        self.own.is_never()
    }

    /// Whether it asks of a row a write leaves what `other` does.
    pub fn leaves_as(&self, other: &Self) -> bool {
        self.leaves() == other.leaves()
    }

    /// The columns of a row a write leaves that say whether it is kept.
    pub fn judged_by(&self) -> Vec<ColumnName> {
        ErasedCondition::all(self.leaves().to_vec()).columns()
    }

    /// Whether the values `set` sets say alone that a write leaving them is not kept.
    pub fn excludes(&self, set: &Changeset) -> bool {
        self.leaves().iter().any(|left| left.excludes(set))
    }

    /// What the row of `target` that a row left points to meets, `column` being given its key,
    /// `value`: to be read by each policy, but one that itself holds the row to that very value.
    /// `None` where every one does.
    pub(crate) fn asks_of(
        &self,
        target: &'static EntityInfo,
        column: ColumnName,
        value: &Value,
    ) -> Option<ErasedCondition> {
        let left = self.leaves();
        let mut readings = match self.each {
            Some(each) => each(target),
            None => vec![(self.reaches.rows)(target)],
        };
        // Told apart by their places alone, so none is excused where one is missing.
        if readings.len() == left.len() {
            let mut left = left.iter();
            readings.retain(|_| !left.next().is_some_and(|left| left.holds(column, value)));
        }
        (!readings.is_empty()).then(|| ErasedCondition::all(readings))
    }

    fn leaves(&self) -> &[ErasedCondition] {
        self.left.as_deref().unwrap_or(slice::from_ref(&self.own))
    }

    /// What a row a write leaves meets, apart from what it is reached by.
    pub(crate) fn split(mut self) -> (Self, ErasedCondition) {
        let left = self.left.take().map(ErasedCondition::all);
        let left = left.unwrap_or_else(|| self.own.clone());
        (self, left)
    }
}

/// No row: what an order of a union reaches, its sides being done with their rows once they answered.
pub(crate) const ANSWERED_ALONE: Reaches = Reaches {
    reader: None,
    rows: |_| {
        let refused = Value::Refused(SqlType::Bool, NOT_ANSWERED);
        ErasedCondition(Node::Holds(Expr::Value(refused)))
    },
};

/// Nothing beside being live: what a relation of an unscoped statement reaches, and one of a
/// grant's own condition, which no grant on what it reaches narrows.
pub(crate) const LIVE_ALONE: Reaches = Reaches {
    reader: None,
    rows: |_| ErasedCondition::always(),
};
