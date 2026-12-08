//! Test doubles shared by the crate's unit tests.

/// A reader answering `set`'s values by name, and nothing else: the
/// deployment's variables, as a test names them.
pub(crate) fn vars(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let set: Vec<(String, String)> = set
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| {
        set.iter()
            .find(|(set, _)| set == name)
            .map(|(_, value)| value.clone())
    }
}
