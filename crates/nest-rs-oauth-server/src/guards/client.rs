//! [`ClientGuard`] — [`ClientAuthenticationGuard`] over the clients this server
//! registers.

use super::client_authentication::ClientAuthenticationGuard;
use crate::strategies::ClientSecretBasicStrategy;

/// The guard of a token endpoint whose clients
/// [`OAuthServerConfig<P>`](crate::OAuthServerConfig) registers: RFC 6749
/// §2.3.1's HTTP Basic pair checked against the registry, provided by
/// [`OAuthServerModule<P>`](crate::OAuthServerModule) and bound with
/// `#[use_guards(ClientGuard<P>)]`.
pub type ClientGuard<P> = ClientAuthenticationGuard<ClientSecretBasicStrategy<P>>;
