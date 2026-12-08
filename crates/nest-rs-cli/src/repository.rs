//! The framework's repository, as the release this CLI is published from left it.

/// The repository's home, as the manifest names it.
pub(crate) const HOME: &str = env!("CARGO_PKG_REPOSITORY");

/// The feature every scaffold mirrors, from the repository's root.
pub(crate) const EXEMPLAR: &str = "demo/crates/features/src/users";

/// The URL of `path` in the repository at the tag this release is published
/// from, `v<version>`: `main` carries the next major, and a line's branch its
/// later minors, which a project on this one does not build. GitHub's `tree`
/// form, which serves a folder and redirects for a file; the only place this
/// crate builds a URL of the repository.
pub(crate) fn url_of(path: &str) -> String {
    url_of_on(HOME, env!("CARGO_PKG_VERSION"), path)
}

/// [`url_of`], for the release `version` of a repository a manifest names
/// `home`.
fn url_of_on(home: &str, version: &str, path: &str) -> String {
    format!("{}/tree/v{version}/{path}", home.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::{EXEMPLAR, url_of, url_of_on};

    #[test]
    fn a_file_of_the_repository_is_named_at_the_tag_this_release_is_published_from() {
        let repository = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            url_of("demo/apps/api"),
            format!("{repository}/tree/v{version}/demo/apps/api")
        );
        assert_eq!(
            url_of(EXEMPLAR),
            format!("{repository}/tree/v{version}/demo/crates/features/src/users")
        );
    }

    #[test]
    fn a_file_s_url_is_one_url_whatever_the_repository_s_home_ends_with() {
        for home in [
            "https://example.org/Acme/Widgets/",
            "https://example.org/Acme/Widgets",
        ] {
            assert_eq!(
                url_of_on(home, "1.2.3", "demo/apps/api"),
                "https://example.org/Acme/Widgets/tree/v1.2.3/demo/apps/api",
                "{home}"
            );
        }
    }
}
