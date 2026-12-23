use std::io;
use std::sync::Arc;
use std::time::Duration;

use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::extension::ClientId;
use nest_rs_config::__private::crypto_provider;
use nest_rs_config::{ClientTls, ConfigError, ConfigService, Namespaced as _};
use nest_rs_core::Secret;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::pem::PemObject as _;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use url::Host;

use super::error::{SmtpError, Step};
use crate::MailConfig;
use crate::backend::SmtpServer;
use crate::config::held;

/// What opening a session with the configured server takes, read once at the boot.
pub(super) struct SmtpDialer {
    pub(super) server: SmtpServer,
    /// Who the client says it is: the configured sender's domain.
    pub(super) hello: ClientId,
    credentials: Option<Secret<(String, String)>>,
    connector: TlsConnector,
    /// The name the server's certificate must carry.
    name: ServerName<'static>,
    connect_timeout: Duration,
    pub(super) command_timeout: Duration,
}

impl SmtpDialer {
    pub(super) fn new(server: SmtpServer, config: &MailConfig) -> nest_rs_config::Result<Self> {
        let credentials = held(&config.username).then(|| {
            Secret::new((
                config.username.expose_secret().clone(),
                config.password.expose_secret().clone(),
            ))
        });
        Ok(Self {
            name: server_name(&server)?,
            server,
            hello: ClientId::Domain(config.sender()?.domain().to_owned()),
            credentials,
            connector: connector(&config.tls)?,
            connect_timeout: config.connect_timeout,
            command_timeout: config.command_timeout,
        })
    }

    pub(super) async fn connect(&self) -> Result<TcpStream, SmtpError> {
        let port = self.server.port;
        let stream = within(Step::Connection, self.connect_timeout, async {
            match &self.server.host {
                Host::Domain(name) => TcpStream::connect((name.as_str(), port)).await,
                Host::Ipv4(address) => TcpStream::connect((*address, port)).await,
                Host::Ipv6(address) => TcpStream::connect((*address, port)).await,
            }
            .and_then(|stream| {
                // Each command is one small write awaiting its answer.
                stream.set_nodelay(true)?;
                Ok(stream)
            })
            .map_err(SmtpError::Unreachable)
        })
        .await?;
        Ok(stream)
    }

    pub(super) async fn encrypt(
        &self,
        stream: TcpStream,
    ) -> Result<TlsStream<TcpStream>, SmtpError> {
        within(Step::Handshake, self.connect_timeout, async {
            self.connector
                .connect(self.name.clone(), stream)
                .await
                .map_err(handshake)
        })
        .await
    }

    pub(super) fn credentials(&self) -> Option<Credentials> {
        self.credentials.as_ref().map(|held| {
            let (user, password) = held.expose_secret().clone();
            Credentials::new(user, password)
        })
    }
}

/// `exchange`, or `step` said unanswered once `wait` is over.
pub(super) async fn within<T>(
    step: Step,
    wait: Duration,
    exchange: impl Future<Output = Result<T, SmtpError>>,
) -> Result<T, SmtpError> {
    match tokio::time::timeout(wait, exchange).await {
        Ok(answered) => answered,
        Err(_elapsed) => Err(SmtpError::Unanswered { step, within: wait }),
    }
}

fn handshake(error: io::Error) -> SmtpError {
    let env = ConfigService::for_namespace(MailConfig::NAMESPACE);
    SmtpError::Handshake {
        remedy: ClientTls::remedy(&env, "the mail server", MailConfig::URL.key(), &error),
        error,
    }
}

fn server_name(server: &SmtpServer) -> nest_rs_config::Result<ServerName<'static>> {
    match &server.host {
        Host::Ipv4(address) => Ok(ServerName::from(std::net::IpAddr::from(*address))),
        Host::Ipv6(address) => Ok(ServerName::from(std::net::IpAddr::from(*address))),
        #[expect(
            clippy::map_err_ignore,
            reason = "its one reason is the sentence written here"
        )]
        Host::Domain(name) => ServerName::try_from(name.clone()).map_err(|_| {
            ConfigError::parse(
                MailConfig::URL.var(MailConfig::NAMESPACE),
                "names a host no certificate can: write the mail server's DNS name",
            )
        }),
    }
}

/// The client side of every handshake, its verifier rustls's own.
pub(super) fn connector(tls: &ClientTls) -> nest_rs_config::Result<TlsConnector> {
    let refuse = |key: &str, error: &dyn std::fmt::Display| {
        ConfigError::parse(
            nest_rs_config::var_name(MailConfig::NAMESPACE, key),
            format!("cannot be used for a TLS connection: {error}"),
        )
    };
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(
        CertificateDer::pem_slice_iter(tls.authorities_pem()).filter_map(Result::ok),
    );
    let config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|error| refuse(MailConfig::URL.key(), &error))?
        .with_root_certificates(roots);
    let config = match tls.identity_pem() {
        None => config.with_no_client_auth(),
        Some((chain, key)) => {
            #[expect(
                clippy::map_err_ignore,
                reason = "the PEM parser's error quotes the line it choked on"
            )]
            let key = PrivateKeyDer::from_pem_slice(key)
                .map_err(|_| refuse("TLS_KEY", &"it holds no PRIVATE KEY block"))?;
            let chain = CertificateDer::pem_slice_iter(chain)
                .filter_map(Result::ok)
                .collect();
            config
                .with_client_auth_cert(chain, key)
                .map_err(|error| refuse("TLS_CERT", &error))?
        }
    };
    Ok(TlsConnector::from(Arc::new(config)))
}
