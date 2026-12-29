use std::marker::PhantomData;
use std::str::FromStr;

use nest_rs_core::__private::{Sentence, sentence, short_type_name};

use crate::{PipeError, pipe::Pipe};

/// Parse a `String` into any `T: FromStr`. Covers integer, float, and bool
/// parsing (aliases below) and any enum implementing `FromStr`.
pub struct Parse<T>(PhantomData<fn() -> T>);

impl<T: FromStr> Pipe for Parse<T> {
    type In = String;
    type Out = T;
    #[expect(
        clippy::map_err_ignore,
        reason = "the refusal is the client's 400: it names the expected shape, never a parser's internals"
    )]
    fn transform(input: String) -> Result<T, PipeError> {
        input.parse::<T>().map_err(|_| {
            let wanted = short_type_name::<T>();
            PipeError::__saying(Sentence::new(
                sentence::NOT_PARSED,
                [("type", wanted.into())],
            ))
        })
    }
}

/// Parse the input string into an `i64`.
pub type ParseInt = Parse<i64>;
/// Parse the input string into an `f64`.
pub type ParseFloat = Parse<f64>;
/// Parse the input string into a `bool`.
pub type ParseBool = Parse<bool>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_int_accepts_a_number_and_rejects_text() {
        assert_eq!(ParseInt::transform("42".into()).unwrap(), 42);
        let err = ParseInt::transform("nope".into()).unwrap_err();
        assert!(err.to_string().contains("i64"));
    }

    #[test]
    fn parse_bool_round_trips() {
        assert!(ParseBool::transform("true".into()).unwrap());
        assert!(ParseFloat::transform("1.5".into()).is_ok());
    }
}
