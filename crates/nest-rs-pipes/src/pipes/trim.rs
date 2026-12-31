use crate::FieldPipe;

/// Strip surrounding whitespace from a `String`.
pub struct Trim;

impl FieldPipe for Trim {
    type Value = String;
    fn normalize(value: &mut String) {
        *value = value.trim().to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pipe;

    #[test]
    fn trim_strips_surrounding_whitespace() {
        assert_eq!(Trim::transform("  hi \n".into()).unwrap(), "hi");
    }
}
