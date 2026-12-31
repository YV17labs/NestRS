use crate::FieldPipe;

/// Full Unicode uppercasing via `str::to_uppercase`: locale-independent, and
/// can change the string's length (e.g. 'ß' → "SS") — not a per-char ASCII fold.
pub struct Uppercase;

impl FieldPipe for Uppercase {
    type Value = String;
    fn normalize(value: &mut String) {
        *value = value.to_uppercase();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pipe;

    #[test]
    fn case_folds_to_upper() {
        assert_eq!(Uppercase::transform("aa".into()).unwrap(), "AA");
    }
}
