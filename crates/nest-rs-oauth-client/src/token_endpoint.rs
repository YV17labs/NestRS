//! [`TokenEndpoint`] — an access token asked of its endpoint with no user before a
//! browser: RFC 6749's client credentials, or a refresh token.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use nest_rs_authn::AuthError;
use nest_rs_config::ClientTls;
use nest_rs_core::Secret;
use oauth2::basic::BasicClient;
use oauth2::{
    ClientId, ClientSecret, EndpointNotSet, EndpointSet, RefreshToken, Scope, TokenResponse as _,
    TokenUrl,
};

use crate::client::{Endpoint, Observed, TOKEN_ENDPOINT, verified};

/// What a token is asked with.
pub struct TokenRequest {
    /// The token endpoint, `https` alone.
    pub token_url: String,
    /// The client, authenticated by HTTP Basic.
    pub client_id: String,
    /// The client's secret.
    pub client_secret: Secret<String>,
    /// The scopes asked for, the server's default where empty.
    pub scopes: Vec<String>,
    /// The refresh token traded for each access token (RFC 6749 §6); with none, the
    /// client asks for itself (§4.4).
    pub refresh_token: Option<Secret<String>>,
    /// What the endpoint's certificate must chain to.
    pub tls: ClientTls,
}

/// An access token, and how long the endpoint says it lasts.
#[derive(Debug)]
pub struct IssuedToken {
    /// The bearer credential.
    pub access_token: Secret<String>,
    /// How long it is good for, where the endpoint says.
    pub expires_in: Option<Duration>,
}

/// A client of one token endpoint, under the bounds and the refusals of
/// [`OAuthClient`](crate::OAuthClient)'s calls.
pub struct TokenEndpoint {
    client:
        BasicClient<EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>,
    token_url: String,
    scopes: Vec<Scope>,
    /// The last one the endpoint issued, in memory alone.
    refresh_token: Mutex<Option<Secret<String>>>,
    http: reqwest::Client,
}

impl fmt::Debug for TokenEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenEndpoint").finish_non_exhaustive()
    }
}

impl TokenEndpoint {
    /// A client asking as `request` says; it dials nothing.
    pub fn new(request: TokenRequest) -> Result<Self, AuthError> {
        let url = TokenUrl::new(request.token_url.clone()).map_err(|error| {
            AuthError::failed_because("the token endpoint does not parse as a URL", error)
        })?;
        Ok(Self {
            client: BasicClient::new(ClientId::new(request.client_id))
                .set_client_secret(ClientSecret::new(
                    request.client_secret.expose_secret().clone(),
                ))
                .set_token_uri(url),
            token_url: request.token_url,
            scopes: request.scopes.into_iter().map(Scope::new).collect(),
            refresh_token: Mutex::new(request.refresh_token),
            http: verified(&request.tls, None)?,
        })
    }

    /// A fresh token; a refresh token issued beside it replaces the one held.
    pub async fn token(&self) -> Result<IssuedToken, AuthError> {
        let endpoint = Endpoint {
            role: TOKEN_ENDPOINT,
            url: &self.token_url,
            setting: None,
        };
        let observed = Observed::over(&self.http);
        let held = self
            .held()
            .as_ref()
            .map(|held| held.expose_secret().clone());
        let refreshes = held.is_some();
        let answered = match held {
            Some(held) => {
                self.client
                    .exchange_refresh_token(&RefreshToken::new(held))
                    .add_scopes(self.scopes.iter().cloned())
                    .request_async(&observed)
                    .await
            }
            None => {
                self.client
                    .exchange_client_credentials()
                    .add_scopes(self.scopes.iter().cloned())
                    .request_async(&observed)
                    .await
            }
        };
        let token = answered.map_err(|error| observed.failure(&endpoint, error))?;
        if let Some(issued) = token.refresh_token().filter(|_| refreshes) {
            *self.held() = Some(Secret::new(issued.secret().clone()));
        }
        Ok(IssuedToken {
            access_token: Secret::new(token.access_token().secret().clone()),
            expires_in: token.expires_in(),
        })
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<Secret<String>>> {
        self.refresh_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
