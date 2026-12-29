//! [`ColumnName`] — a column's name: a field's, or a group's and one of its members'.

use std::fmt;

/// The name of a column, `shipping_city` being the member `city` of the group `shipping`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnName {
    pub(crate) column: &'static str,
    pub(crate) member: Option<&'static str>,
}

impl ColumnName {
    /// The column `column`, of no group.
    pub const fn new(column: &'static str) -> Self {
        Self {
            column,
            member: None,
        }
    }

    /// Whether it is one of a group's.
    pub const fn is_of_a_group(&self) -> bool {
        self.member.is_some()
    }

    /// Its byte at `place`, where it has one.
    pub(crate) const fn byte(self, place: usize) -> Option<u8> {
        let column = self.column.as_bytes();
        if place < column.len() {
            return Some(column[place]);
        }
        let Some(member) = self.member else {
            return None;
        };
        if place == column.len() {
            return Some(b'_');
        }
        let place = place - column.len() - 1;
        if place < member.len() {
            return Some(member.as_bytes()[place]);
        }
        None
    }

    /// Whether `other` names the same column, however it is made.
    pub(crate) const fn is(self, other: Self) -> bool {
        let mut place = 0;
        loop {
            match (self.byte(place), other.byte(place)) {
                (None, None) => return true,
                (Some(one), Some(other)) if one == other => place += 1,
                _ => return false,
            }
        }
    }
}

impl fmt::Display for ColumnName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.column)?;
        self.member.map_or(Ok(()), |member| write!(f, "_{member}"))
    }
}

/// Its text, quoted.
impl fmt::Debug for ColumnName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_string())
    }
}
