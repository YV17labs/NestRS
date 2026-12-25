//! [`Backend`] — the transport `<PREFIX>_MAIL__URL` names, read off its scheme.

use std::fmt;

use nest_rs_config::__private::{carries_userinfo, is_loopback};
use nest_rs_config::ConfigService;
use url::{Host, Url};

use crate::MailConfig;
use crate::folder::MailFolder;

/// The transport a URL names, parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    /// `memory:///`: every mail accepted and none sent, for development and
    /// tests.
    Memory,
    /// `file:///`: every mail kept in a folder and none sent, for development.
    File(MailFolder),
    /// `smtps://` or `smtp://`: a mail server.
    Smtp(SmtpServer),
}

/// A mail server, and how a connection to it is encrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SmtpServer {
    pub(crate) host: Host,
    pub(crate) port: u16,
    pub(crate) security: Security,
}

/// How a connection is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Security {
    /// TLS from the first byte.
    Tls,
    /// A connection opened in clear, encrypted before anything is said on it.
    StartTls,
    /// Nothing is encrypted.
    Plaintext,
}

/// Why a URL names no transport, a sentence that never quotes the URL, whose
/// userinfo may hold a credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsendable {
    /// No URL, one of another scheme, or one naming no host.
    NoServer,
    /// `memory://` with anything after it.
    MemoryPart,
    /// `file://` followed by no path of this machine.
    NoFolder,
    /// `file:///` alone, in a process no target folder holds.
    NoTarget,
    /// A user or a password in the URL.
    Userinfo,
    /// A path or a fragment after the host.
    Path,
    /// A parameter other than `tls=none`.
    Parameter,
    /// `tls` beside `smtps://`.
    TlsBesideSmtps,
    /// `tls=required` beside `smtp://`.
    TlsRequired,
}

impl Unsendable {
    /// The sentence `env`'s mailer refuses its URL with.
    pub(crate) fn reason(self, env: &ConfigService) -> String {
        match self {
            Self::NoServer => {
                "names no mail server: write `smtps://<host>` or `smtp://<host>`, \
                               or `file:///` in development"
            }
            Self::MemoryPart => "names something after `memory:///`, which takes nothing: drop it",
            Self::NoFolder => "names no folder: write its whole path, `file:///home/ada/mails`",
            Self::NoTarget => {
                "names no folder, and this process was built in no target folder: write one, \
                 `file:///home/ada/mails`"
            }
            Self::Userinfo => {
                return format!(
                    "carries a user or a password: set them in {} and {}",
                    env.var_name(MailConfig::USERNAME.key()),
                    env.var_name(MailConfig::PASSWORD.key()),
                );
            }
            Self::Path => "names a path, which a mail server has none of: drop it",
            Self::Parameter => {
                "takes no parameter but `tls=none`, which opens the connection in plaintext"
            }
            Self::TlsBesideSmtps => {
                "says `tls` beside `smtps://`, which speaks TLS from its first byte: drop it"
            }
            Self::TlsRequired => "says `tls=required`, which `smtp://` already is: drop it",
        }
        .to_owned()
    }
}

impl Backend {
    /// The transport `url` names, or why it names none.
    pub(crate) fn parse(url: &str) -> Result<Self, Unsendable> {
        #[expect(
            clippy::map_err_ignore,
            reason = "the parser's error may quote the URL, whose userinfo may hold a credential"
        )]
        let parsed = Url::parse(url.trim()).map_err(|_| Unsendable::NoServer)?;
        match parsed.scheme() {
            "memory" if parsed.as_str() == "memory:///" => Ok(Self::Memory),
            "memory" => Err(Unsendable::MemoryPart),
            "file" => folder(&parsed).map(Self::File),
            "smtps" => SmtpServer::implicit_tls(&parsed).map(Self::Smtp),
            "smtp" => SmtpServer::opened_in_clear(&parsed).map(Self::Smtp),
            _ => Err(Unsendable::NoServer),
        }
    }
}

/// The folder `url` names, or the target folder's own where it names none.
fn folder(url: &Url) -> Result<MailFolder, Unsendable> {
    if url.query().is_some() || url.fragment().is_some() {
        return Err(Unsendable::NoFolder);
    }
    if url.as_str() == "file:///" {
        return MailFolder::built_in().ok_or(Unsendable::NoTarget);
    }
    let path = url.to_file_path().ok();
    path.map(MailFolder).ok_or(Unsendable::NoFolder)
}

impl SmtpServer {
    fn implicit_tls(url: &Url) -> Result<Self, Unsendable> {
        let server = Self::named(url, 465, Security::Tls)?;
        if url.query_pairs().any(|(key, _)| key == "tls") {
            return Err(Unsendable::TlsBesideSmtps);
        }
        match url.query() {
            None => Ok(server),
            Some(_) => Err(Unsendable::Parameter),
        }
    }

    fn opened_in_clear(url: &Url) -> Result<Self, Unsendable> {
        let security = match url.query() {
            None => Security::StartTls,
            Some("tls=none") => Security::Plaintext,
            Some("tls=required") => return Err(Unsendable::TlsRequired),
            Some(_) => return Err(Unsendable::Parameter),
        };
        Self::named(url, 587, security)
    }

    fn named(url: &Url, port: u16, security: Security) -> Result<Self, Unsendable> {
        if carries_userinfo(url) {
            return Err(Unsendable::Userinfo);
        }
        if !matches!(url.path(), "" | "/") || url.fragment().is_some() {
            return Err(Unsendable::Path);
        }
        // A scheme the URL standard does not know keeps its host as written.
        let host = url
            .host_str()
            .and_then(|host| Host::parse(host).ok())
            .ok_or(Unsendable::NoServer)?;
        Ok(Self {
            host,
            port: url.port().unwrap_or(port),
            security,
        })
    }

    /// Whether the connection stays on this machine.
    pub(crate) fn on_loopback(&self) -> bool {
        is_loopback(&self.host.to_string())
    }
}

/// The server as a line names it, which carries no credential.
impl fmt::Display for SmtpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = match self.security {
            Security::Tls => "smtps",
            Security::StartTls | Security::Plaintext => "smtp",
        };
        write!(f, "{scheme}://{}:{}", self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_config::var_name;

    use super::*;

    #[test]
    fn a_url_names_its_server_its_port_and_its_encryption() {
        for (url, shown, security) in [
            ("smtps://mail.test", "smtps://mail.test:465", Security::Tls),
            (
                "smtps://mail.test:2465/",
                "smtps://mail.test:2465",
                Security::Tls,
            ),
            (
                "smtp://MAIL.test",
                "smtp://mail.test:587",
                Security::StartTls,
            ),
            (" smtp://[::1]:25 ", "smtp://[::1]:25", Security::StartTls),
            (
                "smtp://mail.test?tls=none",
                "smtp://mail.test:587",
                Security::Plaintext,
            ),
        ] {
            let Ok(Backend::Smtp(server)) = Backend::parse(url) else {
                panic!("{url} names a server");
            };
            assert_eq!(server.to_string(), shown, "{url}");
            assert_eq!(server.security, security, "{url}");
        }
        assert_eq!(Backend::parse(" memory:/// "), Ok(Backend::Memory));
        let folder = |path: &str| Ok(Backend::File(MailFolder(path.into())));
        assert_eq!(Backend::parse("file:///srv/a%20b"), folder("/srv/a b"));
        let Ok(Backend::File(MailFolder(own))) = Backend::parse("file:///") else {
            panic!("the target folder's own");
        };
        assert!(own.with_file_name("CACHEDIR.TAG").is_file(), "{own:?}");
    }

    #[test]
    fn a_url_naming_no_transport_is_refused_without_being_quoted() {
        for (url, why) in [
            ("s3cr3t", Unsendable::NoServer),
            ("https://ada:s3cr3t@mail.test", Unsendable::NoServer),
            ("smtps:s3cr3t", Unsendable::Path),
            ("smtp:///", Unsendable::NoServer),
            ("smtps://s3cr3t%20", Unsendable::NoServer),
            ("memory://s3cr3t", Unsendable::MemoryPart),
            ("memory:///s3cr3t", Unsendable::MemoryPart),
            ("memory:///?s3cr3t", Unsendable::MemoryPart),
            ("file://s3cr3t/mails", Unsendable::NoFolder),
            ("file:///mails?s3cr3t", Unsendable::NoFolder),
            ("file:///#s3cr3t", Unsendable::NoFolder),
            ("smtps://ada:s3cr3t@mail.test", Unsendable::Userinfo),
            ("smtp://s3cr3t@mail.test?tls=none", Unsendable::Userinfo),
            ("smtps://mail.test/s3cr3t", Unsendable::Path),
            ("smtps://mail.test#s3cr3t", Unsendable::Path),
            ("smtp://mail.test?s3cr3t", Unsendable::Parameter),
            ("smtp://mail.test?tls=s3cr3t", Unsendable::Parameter),
            ("smtp://mail.test?tls=none&s3cr3t", Unsendable::Parameter),
            ("smtps://mail.test?s3cr3t", Unsendable::Parameter),
            ("smtps://mail.test?tls=none", Unsendable::TlsBesideSmtps),
            ("smtps://mail.test?tls=s3cr3t", Unsendable::TlsBesideSmtps),
            ("smtp://mail.test?tls=required", Unsendable::TlsRequired),
        ] {
            let refused = Backend::parse(url).expect_err(url);
            assert_eq!(refused, why, "{url}");
            let said = refused.reason(&ConfigService::for_namespace("mail"));
            assert!(!said.contains("s3cr3t"), "{said}");
        }
        for namespace in ["mail", "mail__newsletter"] {
            let said = Unsendable::Userinfo.reason(&ConfigService::for_namespace(namespace));
            for key in ["USERNAME", "PASSWORD"] {
                assert!(said.contains(&var_name(namespace, key)), "{said}");
            }
        }
    }

    #[test]
    fn the_loopback_is_told_from_the_network() {
        for (url, loopback) in [
            ("smtp://localhost", true),
            ("smtp://127.0.0.1", true),
            ("smtp://[::1]", true),
            ("smtp://mail.test", false),
        ] {
            let Ok(Backend::Smtp(server)) = Backend::parse(url) else {
                panic!("{url} names a server");
            };
            assert_eq!(server.on_loopback(), loopback, "{url}");
        }
    }
}
