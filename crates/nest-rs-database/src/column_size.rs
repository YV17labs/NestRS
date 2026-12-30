//! [`ColumnSize`] — how much a column holds at most, as its field says it.

use std::fmt;

use crate::value::{ColumnType, Scalar, SqlType, Value};

/// How much a column holds at most: `varchar(200)`, `numeric(10,2)`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnSize {
    /// So many characters.
    Length(u32),
    /// So many digits, of which `scale` past the point: under zero, a column rounds before it.
    Digits {
        /// All of them.
        precision: u32,
        /// Those past the point.
        scale: i32,
    },
}

impl ColumnSize {
    /// `most` characters, of a column whose field is a `T`.
    #[track_caller]
    pub const fn length<T: ColumnType>(most: u32) -> Self {
        assert!(
            matches!(<T::Scalar as Scalar>::SQL, SqlType::Text),
            "`length` is how many characters a text holds at most, and this column holds no text: take it off"
        );
        assert!(
            1 <= most && most <= 10_485_760,
            "a length goes from 1 to 10485760 characters"
        );
        Self::Length(most)
    }

    /// `precision` digits, `scale` of them past the point, of a column whose field is a `T`.
    #[track_caller]
    pub const fn digits<T: ColumnType>(precision: u32, scale: u32) -> Self {
        assert!(
            matches!(<T::Scalar as Scalar>::SQL, SqlType::Numeric),
            "`precision` is how many digits a `Decimal` holds at most, and this column holds none: take it off"
        );
        assert!(
            1 <= precision && precision <= 1_000 && scale <= precision,
            "`precision` counts every digit, 1 to 1000 of them, and `scale` those past the point, never more"
        );
        Self::Digits {
            precision,
            scale: scale.cast_signed(),
        }
    }

    /// Whether a column of it holds `value` as it is.
    pub fn takes(self, value: &Value) -> bool {
        match (self, value) {
            (Self::Length(most), Value::Text(held)) => is_within(held, most),
            (Self::Length(most), Value::Label(_, held)) => is_within(held, most),
            (Self::Digits { precision, scale }, Value::Numeric(held)) => {
                let (mut digits, mut past) = (held.mantissa(), i64::from(held.scale()));
                while past > 0 && digits % 10 == 0 {
                    digits /= 10;
                    past -= 1;
                }
                let count = digits.unsigned_abs().checked_ilog10();
                let count = count.map_or(0, |log| i64::from(log) + 1);
                let (precision, scale) = (i64::from(precision), i64::from(scale));
                past <= scale && count - past <= precision - scale
            }
            _ => true,
        }
    }
}

/// Whether `held` is of `most` characters at most: never of more than its bytes.
fn is_within(held: &str, most: u32) -> bool {
    let most = most as usize;
    held.len() <= most || held.chars().nth(most).is_none()
}

/// The type whole, as the server prints it.
impl fmt::Display for ColumnSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length(most) => write!(f, "varchar({most})"),
            Self::Digits { precision, scale } => write!(f, "numeric({precision},{scale})"),
        }
    }
}
