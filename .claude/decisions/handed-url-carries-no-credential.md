# A URL the deployment hands to others carries no credential

A setting whose URL leaves the deployment refuses the boot when the URL parser reads a
user or a password in it, in every profile, read or pinned, naming the setting and never
quoting it. RFC 9110 §4.2.4 forbids a sender to generate userinfo in an http(s) URI, and
RFC 3986 §7.5 tells a producer to put no secret password in any. Decided on 2026-12-22 for
security, in place of readings that guessed at a credential in text.

The set is closed: every URL-shaped field of the framework's configurations was read.

| Setting, after `<PREFIX>_` | Handed to |
|---|---|
| `OAUTH__CLIENT__AUTH_URL`, `REDIRECT_URL`, a social provider's `REDIRECT_URL`, any redirect given to `refuse_plaintext_redirect` | the browser signing in |
| `STORAGE__ENDPOINT` | whoever holds a presigned URL |
| `AUTHN__ISSUER`, `AUTHN__AUDIENCE`, on a service that signs | every token's holder |
| `OAUTH__SERVER__CLIENTS[].resources` | the token's `aud` |
| `OPENAPI__TERMS_OF_SERVICE`, `CONTACT_URL`, `LICENSE_URL` | anyone, in `/api-json` |
| `OAUTH__RESOURCE__RESOURCE`, `AUTHORIZATION_SERVERS`, `RESOURCE_DOCUMENTATION`, `RESOURCE_POLICY_URI`, `RESOURCE_TOS_URI` | anyone, in the RFC 9728 document |

`STORAGE__URL`, the OTLP endpoints and Redis's `node` are handed to nobody and refuse
userinfo for reasons of their own, through the same reader. `TOKEN_URL`, `USERINFO_URL`,
the JWK Set's URI and the database and Redis URLs stay outside: the server alone dials
them. A new setting joins the table when someone other than this server reads it.

**One reader, in `nest-rs-config`.** `carries_userinfo` reads a parsed URL,
`value_carries_userinfo` a setting's text. What the parser reads is taken at its word; a
URL it cannot read is refused when it holds an `@`, which fails closed and costs no
working URL; a value with no scheme is no URL. The protected resource keeps a reading of
the text beside it, which refuses the bare `@` RFC 9110 forbids too.

**The display is broader than the boot.** `endpoint_shown` shows a URL holding an `@`
after its authority by its scheme alone, `https://hub.example/@acme` included: a line
that shows less costs nothing, a boot refused costs a deployment. It reads the `@` in the
text as written, since the parser drops a segment before `..`; and a URL naming no host is
shown as that alone, since its scheme may be the credential.

**Refused: every guess at a credential the parser does not see.** Each refused values
that are correct:

- **A password read as a port and a path**: `https://hub.example:8443/@acme`,
  `https://npm.internal:4873/-/web/detail/@acme/sdk`, `http://localhost:3000/@acme/terms`,
  `https://docs.example:8443/contact?to=legal@example.com`.
- **A URL inside a query, at each level of encoding**:
  `?audience=https%3A%2F%2Fapi.example%3A8443%2F%40acme`.
- **Strings of a JSON value**: `{"locations":["https://api.example:8443/@acme"]}`.
- **Client ids, scopes and registered ids**: any holding an `@` after a port, which the
  provider chose and which has no other spelling.
- **A CSP or another security header's text**: `https://unpkg.internal:8443/@acme/widget/`.
- **Prose**: a description showing `ssh://git@github.com/acme/api.git` or
  `postgres://user:password@localhost/db`.
- **The MCP identity's icons and website**: set in code, by no variable.
- **A spelling check on a published URL**: `/terms` and `mailto:legal@example.com`, which
  OpenAPI allows, `https://host:/x`, `?q='a'`. No client was found that one breaks.

**Refused: `validator` for OpenAPI's three.** It adds public impls and a dependency, and
its refusal says a code where the hand reader says a sentence.

**The document's five are also URLs a client opens.** RFC 9728 publishes them for clients,
and a URI a client's URL parser refuses names nothing to one, so each is an `https` or `http`
URL naming a host, its port and IPv6 literal read by the URL standard's parser. That is
correctness, not this rule: OpenAPI's three take a relative reference. What an MCP client
does over such a URI was read in two SDKs' sources, and not run: the Python one requires a
URL of all five, the TypeScript one of four, and each drops the document over one that is
none.

**Limits — what still boots:** a password starting with digits and a slash
(`https://admin:2024/ss@auth.example`), which the parser reads as a port and a path; a
credential with no scheme before it, in OpenAPI's three, an issuer, an audience and a
registered resource; one in a query, a JSON value, a header's text or an id; and a secret
written as a path segment, which `endpoint_shown` shows.
