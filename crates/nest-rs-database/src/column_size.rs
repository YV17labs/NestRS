//! [`ColumnSize`] — how much a column holds at most, as its field says it.

use std::fmt;

use serde::Deserialize;

use crate::value::{ColumnType, Scalar, SqlType, Value};

/// How much a column holds at most: `varchar(200)`, `numeric(10,2)`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "(u32, Option<i32>)")]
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

    /// Whether a column of it rounds some number that `said` holds, which is none where a field says
    /// no size.
    pub fn rounds(self, said: Option<Self>) -> bool {
        match (self, said) {
            (Self::Digits { .. }, None) => true,
            (Self::Digits { scale, .. }, Some(Self::Digits { scale: said, .. })) => said > scale,
            _ => false,
        }
    }

    /// Whether a column of it holds each value one of `other` does, as it is: `other` is none where
    /// nothing bounds that one.
    pub fn holds(self, other: Option<Self>) -> bool {
        match (self, other) {
            (Self::Length(most), Some(Self::Length(other))) => other <= most,
            (
                Self::Digits { precision, scale },
                Some(Self::Digits {
                    precision: whole,
                    scale: places,
                }),
            ) => {
                let before = |precision, scale| i64::from(precision) - i64::from(scale);
                places <= scale && before(whole, places) <= before(precision, scale)
            }
            _ => false,
        }
    }

    /// It as `#[column]` says it, `length = 200`: none of a scale under zero, or past its precision.
    pub fn word(self) -> Option<String> {
        match self {
            Self::Length(most) => Some(format!("length = {most}")),
            Self::Digits { precision, scale } => {
                let scale = u32::try_from(scale)
                    .ok()
                    .filter(|scale| *scale <= precision)?;
                Some(format!("precision = {precision}, scale = {scale}"))
            }
        }
    }
}

/// As the catalog writes one: a length, or a precision and its scale.
impl From<(u32, Option<i32>)> for ColumnSize {
    fn from((most, scale): (u32, Option<i32>)) -> Self {
        match scale {
            None => Self::Length(most),
            Some(scale) => Self::Digits {
                precision: most,
                scale,
            },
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
