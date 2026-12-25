# lettre

nestrs takes lettre for the addresses, the message, the commands and the sign-in
mechanisms, without its `tracing`, its pool and its TLS: the session, the pool and the
bounds are `crates/nest-rs-mail/src/transports/smtp/`. So the entries below say what
lettre's own connection would cost us, more than what a user meets.

## A reply whose second digit is past 5 is unreadable

- **Seen** — 0.11.26: `parse_category` (`src/transport/smtp/response.rs:272-282`) reads a
  second digit from `0` to `5` alone, and `read_response_line`
  (`src/transport/smtp/client/async_connection.rs:489`) no reply text outside UTF-8. RFC
  5321 §4.3.2 asks a client to read a code it does not know by its first digit.
- **Effect** — none on a nestrs user. On lettre's connection, a `571`, which servers answer
  a policy refusal with, is no permanent error but a reply nobody could read, worth a retry.
- **Our side** — `Reply::read` in `crates/nest-rs-mail/src/transports/smtp/reply.rs`.
- **Canary** — none: nothing of ours rests on lettre's reader.
- **Upstream** — not filed.
- **When fixed** — nothing changes here. The session stays ours, since STARTTLS is agreed
  by hand to run its handshake under `ClientTls`.
- **Ticket** —

  > **A reply code whose second digit is above 5 is a parse error**
  >
  > `parse_category` accepts `0` to `5`, so `571 5.7.1 Message refused` is an unreadable
  > response in place of a permanent error, and a caller deciding on `is_permanent()`
  > sends the mail again. RFC 5321 §4.3.2 asks a client that does not know a code to act on
  > its first digit. Could `Category` hold the digits it does not name, and the reply's text
  > be read lossily where it is not UTF-8?

## A refusal given before a message's end is never read

- **Seen** — 0.11.26: `message_iter` writes the whole message and its terminator before it
  calls `read_response`, in `src/transport/smtp/client/async_connection.rs` and in
  `connection.rs`.
- **Effect** — none on a nestrs user. On lettre's connection, a `552` given mid-message
  reads as a network error, worth a retry, or the client waits on a write nobody reads.
- **Our side** — `hand_over` in `crates/nest-rs-mail/src/transports/smtp/session.rs`, on
  the connection nestrs opens itself.
- **Canary** — none, since no lettre connection is opened.
- **Upstream** — not filed.
- **When fixed** — nothing by itself, but a return to lettre's own connection waits for it
  as well as for its reply parser.
- **Ticket** —

  > **A refusal given before the end of a message is never read**
  >
  > `SmtpConnection::message_iter` and its async twin write the whole message, then read
  > the response. A server may refuse a message while it is still being sent (`552 5.3.4
  > message too big`), then close or stop reading: the caller gets a network error in place
  > of the permanent refusal already received, or a write that blocks until the timeout.
  > Could the response be read while the message is written, or at least what was already
  > received be read when a write fails?

## The async transport's `timeout` bounds the dial alone

- **Seen** — 0.11.26: `AsyncSmtpTransportBuilder::timeout` reaches `connect_tokio1`
  (`src/transport/smtp/client/async_net.rs:166`), which waits it on each address's TCP
  connect. The TLS handshake after it, the greeting, and every command and message
  (`async_connection.rs`) wait under none. The blocking transport sets it on the socket's
  reads and writes (`connection.rs:263-267`).
- **Effect** — none on a nestrs user. On lettre's connection, a server that accepts the
  dial and falls silent holds the send for ever.
- **Our side** — `within` in `crates/nest-rs-mail/src/transports/smtp/dialer.rs` bounds the
  dial, the handshake and each exchange, and `Mailer` the whole send.
- **Canary** — none, since no lettre connection is opened.
- **Upstream** — not filed.
- **When fixed** — nothing by itself: our bounds name the step that did not answer.
- **Ticket** —

  > **`AsyncSmtpTransport`'s timeout covers the TCP connect only**
  >
  > `AsyncSmtpTransportBuilder::timeout` bounds each `connect` in
  > `AsyncNetworkStream::connect_tokio1`. The TLS handshake, the greeting and every command
  > then run unbounded, where the blocking transport sets the same value as the socket's
  > read and write timeout. A server that accepts and never answers hangs the send. Could
  > the async connection apply it to the handshake and to each command, or its
  > documentation say what it covers?

## The pool bounds idle connections, never the open ones

- **Seen** — 0.11.26: `PoolConfig::max_size` is the most connections kept idle, as its
  documentation says, and `Pool::connection` (`src/transport/smtp/pool/async_impl.rs`)
  opens a new one whenever none is idle.
- **Effect** — none on a nestrs user. On lettre's pool, a burst of mails opens as many
  connections, and a server refuses a client past its own limit.
- **Our side** — `SmtpPool` in `crates/nest-rs-mail/src/transports/smtp/pool.rs`, whose
  permits bound what is open and keep one connection from the queue.
- **Canary** — none, since lettre's pool is not compiled in.
- **Upstream** — not filed.
- **When fixed** — nothing: a bound upstream would still not keep one from the queue.
- **Ticket** —

  > **A way to bound the connections a pooled transport opens**
  >
  > `PoolConfig::max_size` limits the idle connections kept; a send finding none idle
  > always opens another. Under a burst, the server's own limit (`421 too many
  > connections`) is what stops it. Could a pool take a bound on the connections open at
  > once, a send past it waiting for one?

## An error's text is the server's

- **Seen** — 0.11.26: `code_from_response` (`src/transport/smtp/error.rs:185`) keeps the
  reply's every line as the error's source, which `Display` prints after the code.
- **Effect** — none on a nestrs user. Printed, lettre's error quotes what the server wrote,
  which often holds the recipient's address.
- **Our side** — `SmtpError` in `crates/nest-rs-mail/src/transports/smtp/error.rs` keeps
  the step, the code and the enhanced code, and no word of the server's.
- **Canary** — none: no lettre error reaches ours.
- **Upstream** — not filed.
- **When fixed** — nothing changes here.
- **Ticket** —

  > **Read a refusal's code without printing the server's text**
  >
  > `smtp::Error`'s `Display` ends with the reply's text, and a rejected recipient's reply
  > usually quotes the address (`550 5.1.1 <ada@example.com>: user unknown`), so logging
  > the error logs personal data. `status()` gives the code; could the enhanced code be read
  > too, and the text be left to `source()` instead of `Display`?

## The `tracing` feature writes the credentials

- **Seen** — 0.11.26: `write` logs every command at `debug`
  (`src/transport/smtp/client/async_connection.rs:436`), `AUTH PLAIN` and its encoded
  credentials among them, and the message whole; `Auth::new_from_response` logs each
  challenge decoded (`src/transport/smtp/commands.rs:281-286`).
- **Effect** — none unless an app's own lettre turns the feature on and its filter names the
  target at `debug`: the app then writes its credentials.
- **Our side** — `default-features = false` in the root `Cargo.toml`, and the
  `LibraryClamp` in `crates/nest-rs-mail/src/transports/smtp/transport.rs`.
- **Canary** — none: the clamp stands whatever lettre logs.
- **Upstream** — not filed.
- **When fixed** — the clamp goes, once no record holds a credential, an address or a mail.
- **Ticket** —

  > **The `tracing` feature logs SMTP credentials**
  >
  > `SmtpConnection::write` and its async twin log every byte sent at `debug`, so `AUTH
  > PLAIN <base64>` and the replies to `AUTH LOGIN`'s challenges are in the log, with each
  > message whole. Could commands carrying credentials be logged by their verb alone, and a
  > message by its size?

## A DKIM signature closes no header by default, and a message holds one

- **Seen** — 0.11.26: `DkimConfig::default_config` (`src/message/dkim.rs`) names `From`,
  `Subject`, `To` and `Date` once each, and the documentation of its `headers` says naming
  one twice is not supported, which is RFC 6376 §8.15's way to refuse a header added later.
  `dkim_sign` adds its signature by `Headers::insert_raw` (`src/message/header/mod.rs:108`),
  which replaces the one before. The `dkim` feature brings `rsa`, `sha2` and
  `ed25519-dalek`.
- **Effect** — none on a nestrs user. Signed by lettre's default, a mail can be given a
  second `Subject` on its way and still verify, and a second key's signature replaces the
  first's.
- **Our side** — `MailSigner` in `crates/nest-rs-mail/src/signer.rs`, on aws-lc-rs.
- **Canary** — none: the feature is not compiled in.
- **Upstream** — not filed.
- **When fixed** — nothing by itself: the second crypto provider would remain.
- **Ticket** —

  > **DKIM: support oversigning, and signing with more than one key**
  >
  > `DkimConfig`'s default names each header once, so a `Subject` prepended to a signed
  > message still verifies; RFC 6376 §8.15 answers it by naming a header once more than it
  > stands, which `headers` documents as unsupported. `Message::sign` called twice, for RSA
  > and Ed25519 (RFC 8463), keeps the last signature alone, `insert_raw` replacing the first.
  > Could the default name each header once more, and `sign` add its header rather than
  > replace it?

## A server's offer keeps neither its size nor OAUTHBEARER

- **Seen** — 0.11.26: `ServerInfo::from_response` (`src/transport/smtp/extension.rs:154-170`)
  drops every extension it does not name, `SIZE` among them, and every mechanism but PLAIN,
  LOGIN and XOAUTH2; `Mechanism` has no OAUTHBEARER (RFC 7628).
- **Effect** — none on a nestrs user. On lettre's connection, a mail past the announced size
  is transferred whole to be refused, and a server offering the standard mechanism alone
  takes no token.
- **Our side** — `offer.rs` and `sign_in.rs` in `crates/nest-rs-mail/src/transports/smtp/`.
- **Canary** — none: nothing of ours rests on lettre's reader.
- **Upstream** — not filed.
- **When fixed** — `offer.rs` could read through it, for no gain by itself.
- **Ticket** —

  > **Expose `SIZE` and support `OAUTHBEARER`**
  >
  > `ServerInfo` ignores `SIZE <n>` (RFC 1870), so a caller cannot refuse a message the
  > server announced it will not take, and `Mechanism` lacks `OAUTHBEARER` (RFC 7628), the
  > standard successor of `XOAUTH2`. Could `Extension` hold the size, and `Mechanism` gain
  > the variant?

## A look-alike of an encoded word is left as written, and a run of spaces is lost

- **Seen** — 0.11.26: `HeaderValueEncoder` (`src/message/header/mod.rs:333-389`) encodes the
  words that are not ASCII and writes the others as they are, `=?…?=` among them, which their
  reader decodes. Two spaces in a row are an ASCII word of their own, so `Zoé  Élan` is two
  encoded words with only spaces between, which RFC 2047 §6.2 has a reader drop.
- **Effect** — none on a nestrs user. By lettre's encoder, a subject quoting an encoded word
  shows what it decodes to, and `Zoé  Élan` reads `ZoéÉlan`.
- **Our side** — `header` in `crates/nest-rs-mail/src/transports/smtp/mail.rs` encodes such a
  value whole.
- **Canary** — none: every value lettre would misread goes past its encoder.
- **Upstream** — not filed.
- **When fixed** — `header` keeps its bound on a long word alone.
- **Ticket** —

  > **Encoded words: a look-alike is not encoded, and two spaces between two words are lost**
  >
  > A subject whose text is `=?utf-8?b?SGk=?=` is written verbatim, so its reader shows `Hi`.
  > And `Zoé  Élan`, two spaces between, is written as two encoded words: the empty word
  > between them passes `allowed_str` and flushes the buffer, and RFC 2047 §6.2 has a reader
  > drop whitespace alone between two encoded words. Could a word holding `=?` be encoded, and
  > a blank word join the words being encoded?

## A word past 998 characters is written on one line

- **Seen** — 0.11.26: the same encoder folds at spaces alone, so an unbroken value of
  1,200 characters is one line of about 1,210.
- **Effect** — none on a nestrs user. By lettre's encoder, a server may refuse the mail or cut
  the line: RFC 5322 §2.1.1 stops one at 998 characters.
- **Our side** — the same `header`, which encodes a value holding such a word in words of 45
  bytes, each on a line, and the bounds on a name, a type and a keyed header.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — `header` keeps the look-alike alone.
- **Ticket** —

  > **A header line can pass 998 characters**
  >
  > `HeaderValueEncoder` folds at whitespace only. A value with a word longer than a line,
  > such as a JSON header without spaces, a long file name or a long display name, is written
  > on one line past the 998 characters RFC 5322 §2.1.1 allows. Could such a word be split
  > in encoded words where the header is unstructured, or the value be refused?

## A `multipart/related` says no `type`

- **Seen** — 0.11.26: `MultiPartKind::to_mime` (`src/message/mimebody.rs:230`) writes the boundary
  alone, but for `Encrypted` and `Signed`. RFC 2387 §3.1 requires `type`, the media type of the
  part read first.
- **Effect** — none on a nestrs user. By lettre's header, a strict reader may refuse the images, or
  show the parts as files; none was seen to.
- **Our side** — `shown` in `crates/nest-rs-mail/src/transports/smtp/mail.rs` writes the header
  whole, `type="text/html"` included.
- **Canary** — none: ours is written whatever lettre writes.
- **Upstream** — not filed.
- **When fixed** — `shown` takes `MultiPart::related()` and its own header goes.
- **Ticket** —

  > **`multipart/related` lacks its required `type` parameter**
  >
  > `MultiPart::related()` writes `Content-Type: multipart/related; boundary="…"`. RFC 2387
  > §3.1 says the `type` parameter must be specified, and names the media type of the root
  > part. Could `MultiPartKind::Related` take it, as `Signed` takes `micalg`?
