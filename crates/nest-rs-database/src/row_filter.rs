//! [`RowFilter`] — which rows of a table a statement reaches.

use crate::entity::EntityInfo;
use crate::erased_condition::ErasedCondition;

/// Which rows of a table a statement reaches: what every function writing the name of one asks
/// for, so that none is read, joined or written without it.
#[derive(Clone)]
pub struct RowFilter {
    pub(crate) own: ErasedCondition,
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
            deleted: Deleted::Hidden,
            reaches,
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
}

/// Nothing beside being live: what a relation of an unscoped statement reaches, and one of a
/// grant's own condition, which no grant on what it reaches narrows.
pub(crate) fn live_alone(_: &'static EntityInfo) -> ErasedCondition {
    ErasedCondition::always()
}
