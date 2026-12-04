//! [`ServedAddress`], what a line names a unit by, beside its host and method.

/// Where a unit is served, in the fields its edge's `mounted` line names it by:
/// what joins a line about one unit, a guard's denial, to the line that mounted
/// it. Each value is in the server's words, but two are the request's rather
/// than the site's: [`verb`](Self::verb), the method the client sent, and
/// [`kind`](Self::kind), the operation's.
///
/// An edge's [`UnitView`](crate::UnitView) states it; on a guard's denial, a view
/// stating none has its [`Handler::address`](crate::Handler::address) said
/// instead.
///
/// ```
/// use nest_rs_core::ServedAddress;
///
/// let route = ServedAddress::route("GET", Some("/posts/{id}"));
/// assert_eq!(route.verb, Some("GET"));
/// assert_eq!(route.path, Some("/posts/{id}"));
/// assert_eq!(route.event, None);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServedAddress<'a> {
    /// The HTTP method a request carries, as the conventions or a route spell
    /// it, `_OTHER` for any other token. It is the client's, never one its
    /// route declares: a `HEAD` the router hands a `GET` route says `HEAD`, and
    /// a route answering every method says the one sent.
    pub verb: Option<&'a str>,
    /// The route template a request matched, under the app's prefix, as its
    /// `mounted` or `mounted endpoint` line says it; for a WebSocket message or
    /// an MCP operation, the path its gateway or its endpoint is mounted at.
    pub path: Option<&'a str>,
    /// The kind of operation a GraphQL field runs under: `query`, `mutation`
    /// or `subscription`. It is the operation's, read off the caller's
    /// document — a `#[field_resolver]` runs under whichever reaches it — so
    /// it tells no site from another.
    pub kind: Option<&'a str>,
    /// A GraphQL field, as its site declares it.
    pub field: Option<&'a str>,
    /// A WebSocket event, as its `#[subscribe_message]` declares it.
    pub event: Option<&'a str>,
    /// An MCP tool, by the name it declares.
    pub tool: Option<&'a str>,
    /// An MCP prompt, by the name it declares.
    pub prompt: Option<&'a str>,
    /// An MCP resource, by the template it declares.
    pub resource: Option<&'a str>,
}

impl<'a> ServedAddress<'a> {
    /// An HTTP request: its `verb`, and the template it matched, `None` where
    /// no route matched.
    pub fn route(verb: &'a str, path: Option<&'a str>) -> Self {
        Self {
            verb: Some(verb),
            path,
            ..Self::default()
        }
    }

    /// A GraphQL `field`, run under an operation of `kind`.
    pub fn field(kind: &'a str, field: &'a str) -> Self {
        Self {
            kind: Some(kind),
            field: Some(field),
            ..Self::default()
        }
    }

    /// A WebSocket message's `event`.
    pub fn event(event: &'a str) -> Self {
        Self {
            event: Some(event),
            ..Self::default()
        }
    }

    /// An MCP `tool`.
    pub fn tool(tool: &'a str) -> Self {
        Self {
            tool: Some(tool),
            ..Self::default()
        }
    }

    /// An MCP `prompt`.
    pub fn prompt(prompt: &'a str) -> Self {
        Self {
            prompt: Some(prompt),
            ..Self::default()
        }
    }

    /// An MCP `resource`, by its template.
    pub fn resource(resource: &'a str) -> Self {
        Self {
            resource: Some(resource),
            ..Self::default()
        }
    }

    /// The same unit, under the mount at `path`: a WebSocket message's gateway,
    /// an MCP operation's endpoint, as their `mounted` lines name it.
    ///
    /// ```
    /// use nest_rs_core::ServedAddress;
    ///
    /// let message = ServedAddress::event("send").at("/chat");
    /// assert_eq!(message.path, Some("/chat"));
    /// assert_eq!(message.event, Some("send"));
    /// ```
    #[must_use]
    pub fn at(self, path: &'a str) -> Self {
        Self {
            path: Some(path),
            ..self
        }
    }
}
