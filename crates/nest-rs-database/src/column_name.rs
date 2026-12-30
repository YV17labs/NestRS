//! [`ColumnName`] — a column's name: a field's, or a group's and one of its members'.

use std::fmt;

/// The name of a column, `shipping_city` being the member `city` of the group `shipping`.
#[derive(Clone, Copy)]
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

    /// The column its field names, which opens the name of each of a group's.
    pub const fn field(&self) -> &'static str {
        self.column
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

    /// Whether `word` is it, whatever the case of either.
    pub(crate) fn reads_as(self, word: &str) -> bool {
        let name = (0..).map_while(|place| self.byte(place));
        name.map(|byte| byte.to_ascii_lowercase())
            .eq(word.bytes().map(|byte| byte.to_ascii_lowercase()))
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

/// Two are equal that name one column, a field's or a member's of a group.
impl PartialEq for ColumnName {
    fn eq(&self, other: &Self) -> bool {
        match (self.member, other.member) {
            (None, None) => self.column == other.column,
            _ => self.is(*other),
        }
    }
}

impl Eq for ColumnName {}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_the_same_whether_a_field_or_a_group_holds_it() {
        let of = |column, member| ColumnName {
            column,
            member: Some(member),
        };
        assert_eq!(ColumnName::new("author_id"), of("author", "id"));
        assert_eq!(of("home_floor", "at"), of("home", "floor_at"));
        assert_ne!(ColumnName::new("author"), of("author", "id"));
        assert_ne!(of("author", "id"), of("author", "ids"));
    }
}
