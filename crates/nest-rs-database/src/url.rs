//! [`DatabaseUrl`] — the URL a deployment writes, and [`Address`], what it says.

use std::borrow::Cow;
use std::path::PathBuf;

use nest_rs_config::{ConfigError, ConfigField, ConfigService, Namespaced, Setting, read_material};
use nest_rs_core::__private::percent_decoded;
use nest_rs_core::Secret;

use crate::config::DatabaseConfig;
use crate::engine::{Engine, engine_of};

/// The database's URL, which may carry its password: no format shows it.
#[derive(Clone, Debug, Default)]
pub struct DatabaseUrl {
    text: Secret<String>,
    /// Where it was read from, unless it was inline. It holds no copy of the URL.
    file: Option<Setting>,
}

impl DatabaseUrl {
    /// The whole of it, its password included.
    pub fn expose_secret(&self) -> &str {
        self.text.expose_secret()
    }

    /// The variable that gives it, `_FILE` where that names a file.
    pub fn variable(&self) -> String {
        self.file.as_ref().map_or_else(
            || DatabaseConfig::URL.var(DatabaseConfig::NAMESPACE),
            |file| file.var().to_owned(),
        )
    }

    /// The same URL on the database `database`, every other part of it kept and none read again from
    /// its file; itself where it is no URL.
    #[must_use]
    pub fn on(&self, database: &str) -> Self {
        let Ok(mut url) = ::url::Url::parse(self.expose_secret()) else {
            return self.clone();
        };
        if let Ok(mut path) = url.path_segments_mut() {
            path.clear().push(database);
        }
        String::from(url).into()
    }

    /// What it says, or one sentence on how to write it.
    pub(crate) fn address(&self) -> Result<Address, ConfigError> {
        let text = self.text.expose_secret();
        if text.is_empty() && self.file.is_none() {
            return Err(ConfigError::unset(
                DatabaseConfig::NAMESPACE,
                DatabaseConfig::URL.key(),
                "`DatabaseConfig` has no default URL, since the database it opens is the \
                 deployment's to name",
            ));
        }
        read(text).map_err(|why| ConfigError::parse(self.variable(), why))
    }

    /// What the URL its file holds now says; `None` for one written inline, which a
    /// process never sees change. It blocks.
    pub(crate) fn read_again(&self) -> Result<Option<Address>, ConfigError> {
        let Some(file) = &self.file else {
            return Ok(None);
        };
        let text = file.read_again()?.map(|read| read.value);
        let now = Self {
            text: text.unwrap_or_default().into(),
            file: Some(file.clone()),
        };
        now.address().map(Some)
    }
}

impl From<String> for DatabaseUrl {
    fn from(url: String) -> Self {
        Self {
            text: url.into(),
            file: None,
        }
    }
}

impl From<&str> for DatabaseUrl {
    fn from(url: &str) -> Self {
        url.to_owned().into()
    }
}

impl ConfigField for DatabaseUrl {
    fn overlay(env: &ConfigService, key: &str, base: Self) -> Result<Self, ConfigError> {
        Ok(env.setting(key)?.map_or(base, |mut setting| Self {
            text: std::mem::take(&mut setting.value).into(),
            file: setting.from_file().then_some(setting),
        }))
    }
}

/// Where the database is, and who the pool signs in as.
#[derive(Clone)]
pub(crate) struct Address {
    pub(crate) engine: &'static dyn Engine,
    /// The server's host, or the folder of its socket, which starts with a `/`.
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: Secret<String>,
    pub(crate) database: String,
    /// `None` in plaintext: on a socket, or where the URL says `sslmode=disable`.
    pub(crate) tls: Option<Tls>,
}

/// The files a verified connection is made with.
#[derive(Clone)]
pub(crate) struct Tls {
    /// The authority the server is held to; the system's where none is named.
    pub(crate) authority: Option<PathBuf>,
    /// The client's certificate and its key.
    pub(crate) client: Option<(PathBuf, PathBuf)>,
}

impl Address {
    pub(crate) fn is_socket(&self) -> bool {
        self.host.starts_with('/')
    }

    /// What every line, error and metric names the server by.
    pub(crate) fn endpoint(&self) -> String {
        if self.is_socket() {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

const FORM: &str = "write `postgres://user:password@host:5432/app`, or through a socket \
                    `postgres:///app?host=/run/postgresql&user=user&password=password`, each \
                    part percent-encoded";

/// What `text` says, or why it is refused, quoting none of it.
fn read(text: &str) -> Result<Address, String> {
    let refused = |why: &str| format!("{why}: {FORM}");
    let decoded = |raw: &str| {
        percent_decoded(raw)
            .map(Cow::into_owned)
            .ok_or_else(|| refused("holds a part that is not UTF-8"))
    };
    let url = ::url::Url::parse(text).map_err(|met| refused(&format!("is no URL ({met})")))?;
    let engine = engine_of(url.scheme()).ok_or_else(|| refused("is no Postgres URL"))?;
    let (_, rest) = text.split_once(':').unwrap_or_default();
    if !rest.starts_with("//") {
        return Err(refused("has no `//` after its scheme"));
    }
    let (named, path) = (url.host_str().unwrap_or_default(), url.path());
    // A `/`, `?` or `#` a password holds unencoded ends the host early: a piece of the
    // password would then read as the host or the database, which every line names.
    if url.fragment().is_some() || named.contains(['%', ',']) || path.contains('@') {
        return Err(refused("does not name one server and one database"));
    }

    let mut host = named.to_owned();
    let mut user = decoded(url.username())?;
    let mut password = decoded(url.password().unwrap_or_default())?;
    let database = decoded(path.trim_start_matches('/'))?;
    let mut encrypted = true;
    let (mut authority, mut certificate, mut key) = (None, None, None);
    let parameters = url.query().unwrap_or_default().split('&');
    for parameter in parameters.filter(|parameter| !parameter.is_empty()) {
        let (name, value) = parameter.split_once('=').unwrap_or((parameter, ""));
        let value = decoded(value)?;
        match name {
            "host" if value.starts_with('/') => host = value,
            "user" => user = value,
            "password" => password = value,
            "sslmode" => encrypted = verified(&value)?,
            "sslrootcert" => authority = Some(file(name, &value)?),
            "sslcert" => certificate = Some(file(name, &value)?),
            "sslkey" => key = Some(file(name, &value)?),
            _ => {
                return Err(
                    "holds a parameter it does not take: it takes `host`, the folder of \
                            a socket, `user`, `password`, `sslmode`, `sslrootcert`, `sslcert` \
                            and `sslkey`"
                        .to_owned(),
                );
            }
        }
    }
    for (what, said) in [("host", &host), ("user", &user), ("database", &database)] {
        if said.is_empty() {
            return Err(refused(&format!("names no {what}")));
        }
    }
    if certificate.is_some() != key.is_some() {
        return Err("names one of `sslcert` and `sslkey`: a client certificate takes both".into());
    }
    let tls = (encrypted && !host.starts_with('/')).then_some(Tls {
        authority,
        client: certificate.zip(key),
    });
    Ok(Address {
        engine,
        host,
        port: url.port().unwrap_or(5432),
        user,
        password: password.into(),
        database,
        tls,
    })
}

/// Whether `mode`, a URL's `sslmode`, verifies the server; `disable` encrypts nothing.
fn verified(mode: &str) -> Result<bool, String> {
    match mode {
        "verify-full" => Ok(true),
        "disable" => Ok(false),
        _ => Err(
            "asks for a TLS that does not verify the server: write `sslmode=verify-full`, \
                  which it does unasked, or `sslmode=disable` for a server without TLS"
                .to_owned(),
        ),
    }
}

/// The file `path`, named by `parameter`, once it reads.
fn file(parameter: &str, path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    read_material(&path)
        .map_err(|met| format!("names in `{parameter}` a file that does not read: {met}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(url: &str) -> Address {
        DatabaseUrl::from(url).address().expect(url)
    }

    fn who(address: &Address) -> (&str, u16, &str, &str, &str) {
        (
            &address.host,
            address.port,
            &address.user,
            address.password.expose_secret(),
            &address.database,
        )
    }

    #[test]
    fn a_url_says_where_the_database_is_and_who_signs_in() {
        for url in [
            "postgres://app:p%2Fa+%C3%A9@[::1]/blog",
            "postgresql://x:y@[::1]:5432/blog?user=app&password=p%2Fa+%C3%A9",
        ] {
            let address = says(url);
            assert_eq!(who(&address), ("[::1]", 5432, "app", "p/a+é", "blog"));
            assert_eq!(address.endpoint(), "[::1]:5432");
            assert!(address.tls.is_some(), "verified unasked");
        }
        let address = says("postgres:///blog?host=/cloudsql/x&user=app&password=p");
        assert_eq!(who(&address), ("/cloudsql/x", 5432, "app", "p", "blog"));
        assert_eq!(address.endpoint(), "/cloudsql/x");
        assert!(address.tls.is_none(), "a socket encrypts nothing");
    }

    #[test]
    fn a_url_on_another_database_keeps_every_other_part() {
        for (url, on) in [
            (
                "postgres://app:p%2Fa+%C3%A9@[::1]:6432/blog?sslmode=disable",
                "postgres://app:p%2Fa+%C3%A9@[::1]:6432/other?sslmode=disable",
            ),
            ("postgresql://app@db/blog", "postgresql://app@db/other"),
            ("postgres://app@db", "postgres://app@db/other"),
            (
                "postgres:///blog?host=/run/postgresql&user=app&password=a%26b",
                "postgres:///other?host=/run/postgresql&user=app&password=a%26b",
            ),
            ("mailto:s3cr3t", "mailto:s3cr3t"),
            ("s3cr3t", "s3cr3t"),
        ] {
            assert_eq!(DatabaseUrl::from(url).on("other").expose_secret(), on);
        }
        let named = DatabaseUrl::from("postgres://app@db/blog").on("a/b?c");
        assert_eq!(says(named.expose_secret()).database, "a/b?c");
    }

    #[test]
    fn a_server_is_verified_unless_the_url_says_it_has_no_tls() {
        let encrypted = |mode| {
            let url = DatabaseUrl::from(format!("postgres://app@db/app?sslmode={mode}"));
            url.address().map(|address| address.tls.is_some())
        };
        assert!(encrypted("verify-full").expect("it verifies"));
        assert!(!encrypted("disable").expect("written"));
        for mode in ["allow", "prefer", "require", "verify-ca", ""] {
            let refused = encrypted(mode).expect_err(mode).to_string();
            assert!(refused.contains("`sslmode=verify-full`"), "{refused}");
        }
    }

    /// The marked text is a piece of a password: one written unencoded ends the host
    /// early, and what follows would read as a host, a port, a database or a parameter.
    #[test]
    fn a_url_it_does_not_take_is_refused_in_one_sentence_quoting_none_of_it() {
        for (url, said) in [
            ("s3cr3t", "is no URL"),
            ("mysql://app:s3cr3t@db/app", "is no Postgres URL"),
            ("postgres://app:s3cr3t@/app", "is no URL"),
            ("postgres:///app?user=app&password=s3cr3t", "names no host"),
            ("postgres:/app?host=/s&user=app&password=s3cr3t", "no `//`"),
            ("postgres:/app?host=/s&user=a&password=s3cr3t://", "no `//`"),
            ("postgres://:s3cr3t@db/app", "names no user"),
            ("postgres://app:s3cr3t@db", "names no database"),
            ("postgres://app:1/s3cr3t@db/app", "does not name one server"),
            ("postgres://app:1#s3cr3t@db/app", "does not name one server"),
            ("postgres://app:1?s3cr3t@db/app", "a parameter it does not"),
            ("postgres://app%3As3cr3t%40db/app", "does not name one"),
            ("postgres://app@one,s3cr3t/app", "does not name one server"),
            ("postgres://app:%FFs3cr3t@db/app", "is not UTF-8"),
            ("postgres://app@db/app?hostaddr=s3cr3t", "a parameter it"),
            ("postgres:///app?host=s3cr3t", "a parameter it does not"),
            ("postgres://app@db/app?sslkey=/s3cr3t", "does not read"),
            ("postgres://app@db/app?sslcert=/dev/null", "does not read"),
        ] {
            let refused = DatabaseUrl::from(url).address().err().expect(url);
            let printed = nest_rs_testing::printed(&refused);
            assert!(printed.contains(said), "{url}: {printed}");
            assert!(!printed.contains("s3cr3t"), "{printed}");
        }
        let file = tempfile::NamedTempFile::new().expect("a file");
        let half = format!("postgres://app@db/app?sslcert={}", file.path().display());
        let refused = DatabaseUrl::from(half).address().err().expect("a half");
        assert!(refused.to_string().contains("takes both"), "{refused}");
        assert!(!format!("{:?}", DatabaseUrl::from("s3cr3t")).contains("s3cr3t"));
    }
}
