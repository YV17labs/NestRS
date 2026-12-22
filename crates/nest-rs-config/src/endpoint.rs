//! What the framework reads off a configured endpoint: [`endpoint_shown`], a
//! URL as a sentence may show it, whether it carries a credential, and whether
//! its host is this machine's loopback.

/// `url` as a sentence may show it: scheme, host, port and path — never
/// userinfo, query or fragment, where a credential travels; a value that does
/// not parse is shown as "an unparsable URL". A URL written with an `@` after
/// its host is shown by its scheme alone: a password whose `/` is not
/// percent-encoded reads as a host and a path. One with no host, whose scheme
/// may be the credential itself, is shown as "a URL naming no host", but where
/// its authority is written empty, `memory:///uploads`.
///
/// ```
/// use nest_rs_config::endpoint_shown;
///
/// assert_eq!(
///     endpoint_shown("https://user:s3cr3t@idp.example:8443/token?key=k#f"),
///     "https://idp.example:8443/token",
/// );
/// assert_eq!(endpoint_shown("http://user:s3cr3t@[::1"), "an unparsable URL");
/// assert_eq!(endpoint_shown("https://svc:2024/s3cr3t@idp.example"), "a https: URL");
/// assert_eq!(endpoint_shown("s3cr3t:@idp.example/token"), "a URL naming no host");
/// ```
pub fn endpoint_shown(url: &str) -> String {
    match url::Url::parse(url.trim()) {
        Ok(read) => endpoint_shown_as_written(url, &read),
        Err(_) => "an unparsable URL".to_owned(),
    }
}

/// [`endpoint_shown`] for `read`, the URL a setting's text `written` gave, its
/// path set since where the caller appends one. The text decides what may be
/// shown: the parser resolves a dot segment and drops what stood before it, a
/// password's `@` included.
pub fn endpoint_shown_as_written(written: &str, read: &url::Url) -> String {
    // Any `@` but the one ending the userinfo the parser read may end a password
    // holding the `/`, `?`, `#` or `\` it stopped at.
    let stray = written.matches('@').count() > usize::from(carries_userinfo(read));
    let host = read.host_str().unwrap_or_default();
    // `token:@host`: what reads as a scheme may be the credential. An authority
    // written empty is a file's, or a store's in memory.
    if !read.has_authority() || (stray && host.is_empty()) {
        return "a URL naming no host".to_owned();
    }
    let (scheme, path) = (read.scheme(), read.path());
    if stray {
        return format!("a {scheme}: URL");
    }
    match read.port() {
        Some(port) => format!("{scheme}://{host}:{port}{path}"),
        None => format!("{scheme}://{host}{path}"),
    }
}

/// Whether `url` carries a credential in its userinfo.
pub fn carries_userinfo(url: &url::Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

/// Whether `value`, handed on as written, is a URL carrying a credential. What
/// the parser reads is taken at its word; a URL it cannot read counts when it
/// holds an `@`, as a password's unencoded `/` leaves it; a value with no
/// scheme is no URL.
pub fn value_carries_userinfo(value: &str) -> bool {
    match url::Url::parse(value) {
        Ok(url) => carries_userinfo(&url),
        Err(url::ParseError::RelativeUrlWithoutBase) => false,
        Err(_) => value.contains('@'),
    }
}

/// Whether `host`, a URL's host, names this machine's loopback: `localhost`
/// in any case, or a loopback address, an IPv6 literal with or without its
/// brackets.
pub fn is_loopback(host: &str) -> bool {
    let host = host.strip_circumfix('[', ']').unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "s3cr3t";

    #[test]
    fn userinfo_query_and_fragment_never_appear() {
        for (url, shown) in [
            (
                "https://user:s3cr3t@idp.example/oauth/token?client_secret=s3cr3t#s3cr3t",
                "https://idp.example/oauth/token",
            ),
            ("http://s3cr3t@collector:4318", "http://collector:4318/"),
            (
                "https://[::1]:8443/v1/traces?s3cr3t",
                "https://[::1]:8443/v1/traces",
            ),
            (
                "  https://idp.example:443/jwks  ",
                "https://idp.example/jwks",
            ),
            ("redis://:s3cr3t@cache:6379/0", "redis://cache:6379/0"),
            (
                "file:///run/secrets/collector",
                "file:///run/secrets/collector",
            ),
        ] {
            assert_eq!(endpoint_shown(url), shown, "{url}");
            assert!(!endpoint_shown(url).contains(SECRET), "{url}");
        }
    }

    #[test]
    fn a_value_that_does_not_parse_is_not_echoed() {
        for url in [
            "https://u:s3cr3t@[::1",
            "s3cr3t",
            "https://u:s3cr3t@idp:99999/x",
            "",
        ] {
            assert_eq!(endpoint_shown(url), "an unparsable URL", "{url}");
        }
    }

    /// With no `://`, or no host before an `@`, what reads as a scheme may be the
    /// credential. An authority written empty names a file or a store in memory.
    #[test]
    fn a_url_naming_no_host_is_shown_with_no_part_of_the_value() {
        for url in [
            "s3cr3t:@idp.example/token",
            "s3cr3t:x@idp.example/token",
            "s3cr3t:/x@idp.example/token",
            "s3cr3t:///x@idp.example/token",
            "s3cr3t:/token",
            "mailto:s3cr3t@example.com",
            "localhost:4318",
        ] {
            assert_eq!(endpoint_shown(url), "a URL naming no host", "{url}");
        }
        assert_eq!(endpoint_shown("memory:///uploads"), "memory:///uploads");
    }

    /// A password written unencoded: the parser ends the authority at its first
    /// `/`, `?`, `#` or `\\`, so its rest and the real host read as a path.
    #[test]
    fn an_at_sign_past_the_authority_leaves_the_scheme_alone() {
        for url in [
            "https://svc:2024/s3cr3t@idp.example/token",
            "https://svc:/s3cr3t@idp.example/token",
            "https://svc:443/s3cr3t@idp.example/token",
            "https://svc:2024?s3cr3t@idp.example/token",
            "https://svc:2024#s3cr3t@idp.example/token",
            "https://svc:2024\\s3cr3t@idp.example/token",
            "https://s3/cr3t@idp.example",
            "https://user:pa@s3/cr3t@idp.example",
            "https://svc/s3cr3t@collector.internal/v1/traces",
            "https://svc:2024/s3cr3t@idp.example/../token",
            "https://svc:2024/s3c/r3t@idp.example/../token",
            "https://svc:2024/s3cr3t@idp.example/%2e%2e/token",
            "https://user:pa@svc/s3cr3t@idp.example/../token",
            "https://discord.com/api/users/@me",
        ] {
            assert_eq!(endpoint_shown(url), "a https: URL", "{url}");
        }
    }

    #[test]
    fn userinfo_is_a_user_or_a_password_either_alone_included() {
        for (url, carries) in [
            ("https://user:s3cr3t@minio:9000", true),
            ("https://user@minio", true),
            ("https://:s3cr3t@minio", true),
            ("https://minio:9000", false),
            ("https://minio/a@b", false),
            ("https://minio/?to=a@b", false),
            ("https://@minio", false),
        ] {
            let parsed = url::Url::parse(url).expect(url);
            assert_eq!(carries_userinfo(&parsed), carries, "{url}");
        }
    }

    /// An `@` the parser places in a path or a query is no credential: guessing
    /// at one refuses correct URLs
    /// (`.claude/decisions/handed-url-carries-no-credential.md`).
    #[test]
    fn a_value_carries_a_credential_where_the_parser_says_so_or_cannot_read_it() {
        for (value, carries) in [
            ("https://admin:s3cr3t@auth.example", true),
            ("https://s3cr3t@auth.example/realms/acme", true),
            ("https://admin:s3/cr3t@auth.example", true),
            ("https://admin:s3cr3t@auth.example:99999", true),
            ("https://hub.example:8443/@acme", false),
            ("https://auth.example/x?login_hint=ada@example.com", false),
            ("https://auth.example:99999", false),
            ("svc@acme.iam.gserviceaccount.com", false),
            ("mailto:legal@example.com", false),
            ("urn:acme:auth", false),
            ("/terms", false),
            ("", false),
        ] {
            assert_eq!(value_carries_userinfo(value), carries, "{value}");
        }
    }

    #[test]
    fn loopback_is_localhost_or_a_loopback_address_on_every_spelling() {
        for host in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.3.2.1",
            "::1",
            "[::1]",
            "[0:0:0:0:0:0:0:1]",
        ] {
            assert!(is_loopback(host), "{host}");
        }
        for host in [
            "localhost.example",
            "collector.internal",
            "10.0.0.7",
            "2001:db8::1",
            "[2001:db8::1]",
            "[::1",
            "",
        ] {
            assert!(!is_loopback(host), "{host}");
        }
    }
}
