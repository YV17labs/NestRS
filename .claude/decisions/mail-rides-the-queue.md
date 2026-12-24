# A mail is sent by the queue, from the unit that decided it

2026-12-23. An app wired its own mail client and decided alone what a rollback did to a
mail already gone. The framework holds a unit of work, an outbox and a queue: a mail that
must follow a transaction is a job, and nothing else had to be invented.

**What holds:**

- **Two sends, two words.** `Jobs::push(MailQueue, mail)` commits with the unit;
  `Mailer::send` sends at once, whatever becomes of the unit. Neither guesses which the
  caller meant.
- **A mail is rendered where it is pushed**: a value that cannot be written fails the
  request holding it, and the worker needs neither the struct nor its version.
- **One queue, `nestrs_mail`, and one processor**, which `MailQueueModule` brings. An app
  that only pushes imports nothing of mail's and holds no SMTP credential.
- **The Message-ID is read off the job's id**, so every attempt at one mail goes under one,
  by which a mailbox may fold two copies: delivery is at least once.
- **A queued mail waits up to ten minutes**, the wait RFC 5321 §4.5.3.2.6 gives a server to
  answer a whole message. One cut sooner may have been accepted, and is then sent twice.
- **A mail's first failure is its answer and closes its connection.** `QUIT` is said and
  its answer not waited for: RFC 5321 §4.1.1.10 makes saying it a MUST and waiting a
  SHOULD.
- **Queued mails leave a connection to a mail somebody waits on**, but in a pool of one.
- **A mail revealing a secret is refused by type on a push**: `secrets(…)` answers a
  `MailSecretMessage`, which `MailQueue` does not take.
- **A pushed mail rests in clear, like every job's payload.** The rule against a payload
  value in a stored record governs what the framework writes about a failure, never what an
  app asked it to keep.

**Refused, on the two sends:**

- **A `push` on `Mailer`**: a second way to push, on a type an app without a queue holds.
- **A retry loop of the mail's own**: the queue's survives a crash, and two multiply.
- **One 15-second bound for both sends**: nobody waits on a queued mail, and a bound that
  short sends twice a mail the server accepted late.
- **A health indicator, or a proof at boot**: a mail server that is down would take out of
  service an app whose other requests need no mail, and a queued mail waits it out.

**Refused, on the secret:**

- **Storing one**, sealed or not: the app pushes a command of its own, and the processor
  that mints the secret sends the mail.
- **`Secret::map`, an extension trait, or a flag on `MailMessage`**, to add copies to a mail
  revealing one: each lets the secret out on the way, or trades a refusal by type for one at
  run time. `MailSecretMessage` takes the same four calls and answers itself.

**Refused, on the wire:**

- **Providers' proprietary APIs**: each of those providers accepts SMTP, the standard.
- **Opportunistic STARTTLS**: an attacker on the path strips the offer, and the credentials
  follow in clear. Plaintext is the visible `?tls=none`.
- **Credentials in the URL**: it names a server in lines an operator reads
  (`handed-url-carries-no-credential.md`).
- **lettre's pool and TLS**: its pool bounds idle connections alone, and `ClientTls` is what
  every client of the framework trusts through. The session is ours, since STARTTLS is
  agreed by hand to run its handshake under `ClientTls`.
- **RSET, then the connection used again**: its answer can outlast the send's bound and
  turn a refusal for good into no answer. **RSET before the next mail** delays a mail that
  did nothing.
- **Naming the recipients left after a refusal**, for a count or in search of a permanent
  one: a later `421`, silence or lost connection hides the first refusal.
- **A goodbye on a task of its own**: it outlives the app's close and the connection's
  place in the pool.
- **Rewriting the server's digits under lettre's reader, reading its bytes a second time,
  or waiting for upstream**, for a `571` its reader cannot read
  (`upstream/lettre.md`): the reply is read once, by ours.
- **A second pool for the queue, a lower `concurrency` alone, refusing a pool of one, or a
  public `is_queued`**, to keep a connection from the queue: more to set, a bound beside the
  one that counts, a boot refused on a working deployment, and an API no vendor asked for.

**Refused, on the declaration:**

- **Reading a stored name by Rust's own identifier rule, and names in ASCII alone**: the
  first takes a dependency at run time, the second refuses a name Rust programs use.
- **Running the runtime's rule in a `const` for the literals' words**: its error stands at
  no literal, and beside no other refusal.
- **A transport kit** while one transport exists: the third occurrence is what is
  abstracted.

**What comes next fits without a break.** Templates, locale, the text part and the preview
are new keys on `#[mail]` and new keys in the stored format, its `v` raised: a worker reading
a newer one keeps the mail for a newer worker. DKIM signs inside `SmtpTransport`, and the
unsubscribe headers are keys of the same two kinds.

Held by the types, by the diagnostics of `crates/nest-rs-macro-hygiene` and by the suites of
`crates/nest-rs-mail`.

## 2026-12-23 — several mailers, a signature, a second server

What this entry deferred is built, each in its own entry: the signature
(`mail-is-signed-by-ours.md`), the second server (`mail-fails-over-when-untaken.md`), the
token (`mail-token-asked-once.md`), the events (`mail-events-wait-for-nobody.md`) and the
staging redirect (`mail-redirect-answered-by-staging.md`). Three lines above move:

- **One queue and one consumer a mailer**: `nestrs_mail` is the default one's,
  `nestrs_mail_<name>` a named one's, `MailQueue::of(Newsletter)` naming it. A password
  reset waits behind no newsletter.
- **Every recipient is asked before the mail is refused, by rank.** "Naming the recipients
  left after a refusal" was refused because a later `421` hides the first refusal; the
  refusals already heard are now kept and answer for the mail when the rest cannot be
  asked. Who sent it finds the wrong address without a mail each.
- **An idle connection's goodbye is said by a task of the pool's**, which ends with it. A
  failed mail's is still said in its send.

**`Mailer::check` signs in and sends nothing**, for a task or a route of the app's.
**Refused:** a default `check` on `MailTransport`, which would call healthy a vendor nobody
asked. A proof at boot stays refused.

## 2026-12-24 — a mail holding a secret is pushed like any other

Every mailer's queue is encrypted (`one-ring-encrypts-what-is-stored.md`). Three lines above are
reversed: "A mail revealing a secret is refused by type on a push", "A pushed mail rests in
clear" and, among the refused, "Storing one, sealed or not". `MailSecretMessage` is gone, and
`secrets(…)` stays as the visible line. The hard "no" on a secret in a stored record stands: what
is stored is ciphertext, and the key never rests beside it.

The workaround cost an app a command, a processor and a non-transactional method for each such
mail, and one written wrong stored the link in clear.

**Limit:** an app's own clear queue carrying a `MailMessage` is no longer refused by type; the
page says to declare it `encrypted`.
