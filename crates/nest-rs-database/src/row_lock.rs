//! [`RowLock`] — what is held on the rows a statement reads, and [`IfHeld`], what it does of one
//! another transaction holds.

/// What is held on a row until its transaction ends, any other reading it meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowLock {
    /// No other changes, deletes or locks it, and a row pointing to it is inserted all the same.
    Update,
    /// No other changes or deletes it, and others hold it so too.
    Share,
}

/// What is done of a row that another transaction holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IfHeld {
    /// It is waited for.
    Wait,
    /// It is left out.
    Skip,
    /// Nothing is read.
    Refuse,
}

impl RowLock {
    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Update => " FOR NO KEY UPDATE",
            Self::Share => " FOR SHARE",
        }
    }
}

impl IfHeld {
    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Wait => "",
            Self::Skip => " SKIP LOCKED",
            Self::Refuse => " NOWAIT",
        }
    }
}
