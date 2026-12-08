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

/// A file holding `contents`, removed on drop — the value a `_FILE`
/// variable names.
pub(crate) struct SecretFile(std::path::PathBuf);

impl SecretFile {
    pub(crate) fn new(name: &str, contents: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("nest-rs-storage-{name}-{}", std::process::id()));
        std::fs::write(&path, contents).expect("write the fixture");
        Self(path)
    }

    pub(crate) fn path(&self) -> &str {
        self.0.to_str().expect("a UTF-8 path")
    }
}

impl Drop for SecretFile {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the test tears down its temp file best-effort"
    )]
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
