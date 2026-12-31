//! [`Truth`] — what a condition is of one row, in SQL's own three values.

use std::ops::Not;

/// What a condition is of one row, as far as the row shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2: what judges a row matches it, and a new value must reach each"
)]
pub enum Truth {
    /// SQL's `TRUE`: a filter admits the row.
    True,
    /// SQL's `FALSE`.
    False,
    /// SQL's `UNKNOWN`, from a comparison with a null: a filter admits the row neither
    /// under it nor under its negation.
    Unknown,
    /// What the row alone cannot show, and the database alone answers.
    Undecidable,
}

/// SQL's `NOT`.
impl Not for Truth {
    type Output = Self;

    fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            other => other,
        }
    }
}

impl Truth {
    /// What `holds` says.
    pub fn of(holds: bool) -> Self {
        if holds { Self::True } else { Self::False }
    }

    /// SQL's `AND`: one `FALSE` decides it whatever the others are.
    pub fn all(parts: impl Iterator<Item = Self>) -> Self {
        let mut out = Self::True;
        for part in parts {
            match part {
                Self::False => return Self::False,
                Self::Undecidable => out = Self::Undecidable,
                Self::Unknown if out == Self::True => out = Self::Unknown,
                _ => {}
            }
        }
        out
    }

    /// SQL's `OR`: one `TRUE` decides it whatever the others are.
    pub fn any(parts: impl Iterator<Item = Self>) -> Self {
        let mut out = Self::False;
        for part in parts {
            match part {
                Self::True => return Self::True,
                Self::Undecidable => out = Self::Undecidable,
                Self::Unknown if out == Self::False => out = Self::Unknown,
                _ => {}
            }
        }
        out
    }
}
