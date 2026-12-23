# A mailer's token is asked once, on a task no mail cuts

2026-12-23. Large providers retire passwords on SMTP: the same user signs in with an OAuth
token, which expires. Decided on Correctness, then on Security: a token endpoint may issue a
refresh token once, in an answer nobody can ask for again.

**What holds:**

- **One asking at a time a mailer, whose answer every waiting mail shares**, on a task of its
  own, a minute at most: a mail cut by its bound leaves it running, and the answer is kept.
- **It carries the trace of the mail that asked, and neither its transaction, its tenant nor
  its ability**: the token is every mail's.
- **A token serves until a minute before its end, or until the server refuses it**: a mail
  then tries one fresh token, and no second.
- **The grant is `OAUTH_*`'s, client credentials or a refresh token, or a `MailTokenSource`
  of the app's**, never both. Either beside a password, or on a plaintext connection, fails
  the boot.
- **`nest-rs-oauth-client` asks the endpoint**, under its TLS and its bounds; it quotes the
  code of a refusal and none of its description.
- **OAUTHBEARER (RFC 7628) where the server offers it, XOAUTH2 otherwise**, each written by
  ours: a refusal opens with a challenge, which takes a closing answer where lettre sends the
  token again.

**Refused:**

- **Awaiting the token in the mail that needs it**: its bound would drop an answer already on
  its way, and with it a refresh token issued once.
- **Storing the refresh token an endpoint issues**: the framework would choose where an app's
  credential rests. A `MailTokenSource` stores it, and the page says when one is needed.
- **A variable naming the provider**: its endpoint and scope are two values its own page
  gives, and a list of providers is a list to keep.
- **Signing in with a token as a password under AUTH PLAIN**: no standard says it.

Held by the unit suite of `transports/smtp/` and by `tests/integration/transports/`.
