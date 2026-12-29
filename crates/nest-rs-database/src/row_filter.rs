//! [`RowFilter`] — which rows of a table a statement reaches, and what it may leave of them.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::entity::EntityInfo;
use crate::erased_condition::ErasedCondition;

/// Which rows of a table a statement reaches, and what those a write leaves meet: what every
/// function writing the name of one asks for, so that none is read, joined or written without it.
#[derive(Clone)]
pub struct RowFilter {
    pub(crate) own: ErasedCondition,
    /// What a row a write leaves meets: `own`, where nothing else is said.
    left: Option<ErasedCondition>,
    pub(crate) deleted: Deleted,
    pub(crate) reaches: Reaches,
}

/// What its caller may read of a table a relation reaches, beside being live.
pub type Reaches = fn(&'static EntityInfo) -> ErasedCondition;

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
            deleted: Deleted::Hidden,
            reaches,
        }
    }

    /// The same rows, those a write leaves meeting `left`, and not what they are reached by.
    pub fn leaving(self, left: ErasedCondition) -> Self {
        Self {
            left: Some(left),
            ..self
        }
    }

    /// Every live row, whoever asks, those a relation reaches included.
    pub fn unscoped() -> Self {
        Self::scoped(ErasedCondition::always(), live_alone)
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

    /// The columns of a row a write leaves that say whether it is kept.
    pub fn judged_by(&self) -> Vec<ColumnName> {
        self.leaves().columns()
    }

    /// Whether the values `set` sets say alone that a write leaving them is not kept.
    pub fn excludes(&self, set: &Changeset) -> bool {
        self.leaves().excludes(set)
    }

    fn leaves(&self) -> &ErasedCondition {
        self.left.as_ref().unwrap_or(&self.own)
    }

    /// What a row a write leaves meets, apart from what it is reached by.
    pub(crate) fn split(mut self) -> (Self, ErasedCondition) {
        let left = self.left.take().unwrap_or_else(|| self.own.clone());
        (self, left)
    }
}

/// Nothing beside being live: what a relation of an unscoped statement reaches, and one of a
/// grant's own condition, which no grant on what it reaches narrows.
pub(crate) fn live_alone(_: &'static EntityInfo) -> ErasedCondition {
    ErasedCondition::always()
}
