//! Values written the reader's way: a number, a day, a time.

mod date;
mod number;

pub use date::{FormattedDate, ToDate, ToTime, date, date_time, time};
pub use number::{FormattedNumber, number};

pub(crate) use number::write_number;
