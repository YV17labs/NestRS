use crate::FieldPipe;

/// Full Unicode lowercasing via `str::to_lowercase`: locale-independent, and
/// can change the string's length (e.g. 'İ' → "i̇") — not a per-char ASCII fold.
pub struct Lowercase;

impl FieldPipe for Lowercase {
    type Value = String;
    fn normalize(value: &mut String) {
        *value = value.to_lowercase();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pipe;

    #[test]
    fn case_folds_to_lower() {
        assert_eq!(Lowercase::transform("Aa@X.IO".into()).unwrap(), "aa@x.io");
    }
}
