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
unsubscribe headers are keys of the same two kinds. On 2026-12-25 `html`, then a file's
`content_id`, joined the stored format under `v: 1`, since no release had written one.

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

## 2026-12-24 — a mail carries files, headers, and a link to leave by

- **What a mail says is a key of `#[mail]`, what it carries is a field.** A field no key
  writes is a file, held by its type, so an attached file takes no line of its own.
- **`MailAttachment` is made, stored or an invitation.** A stored one is its key: the process
  that sends the mail reads it at each attempt, before any server is asked, by the app's own
  storage and no user's identity. What is there then is sent. An app that must send the bytes
  it decided on attaches them, or writes a key it never rewrites.
- **The storage binds itself to the mail**, by its feature `mail`, which the umbrella turns on
  where both are. Mail depending on storage linked it twice in the gate's own selection.
- **Two bounds, both constants.** 25 MiB of files a mail, what large servers take once in
  base64; 2 MiB of JSON a job, on every queue (OWASP API4:2023), about 1.5 MiB of files. A
  setting for either is a knob whose right value is the one written.
- **An invitation is asked for by a constructor**, never read off a calendar: one somebody
  else wrote would be shown as the app's own.
- **`unsubscribe` takes an `https` URL and writes the pair RFC 8058 asks**, both signed. The
  token is the app's, `Encrypter::encrypt` under its own purpose: unforgeable, no table.
- **A name a reader would see as another is refused**: Unicode's `Bidi_Control`, an encoded
  word, which some readers decode there against RFC 2047 §5, and a `name` or `filename` among
  the type's parameters, which some save the file under.
- **`Auto-Submitted: auto-generated` goes on every mail but an answer** (RFC 3834 §5).
- **A worker reads a stored mail's format before its files and headers**, so one a newer
  release wrote waits for a newer worker, whatever it holds.

**Refused:**

- **An `attach` key, or `with_attachment`**: a second way to say what the field says.
- **A stream or a URL as a file**: a retry cannot read a stream again, and fetching a URL is
  a server-side request forgery to guard. The app fetches, and attaches the bytes.
- **`mime_guess`** for a file's type: its last release is past the freshness bar, and
  `nest-rs-core` holds the table static files already used.
- **Refusing several recipients on a mail with an unsubscribe link**: the page says one mail a
  reader, since the framework cannot tell whom a link names.

**Limits:**

- **The invitation was never seen in a real reader.** Its form follows RFC 5546 and RFC 6047
  and is held by our own suite alone; no public provider was sent any of this. Closing it is
  sending each kind to real inboxes.
- A pushed mail past about 1.5 MiB of files needs a storage, or `Mailer::send`; a stored
  invitation, the app reading it first; a second named store, an instance on `stored`.
- S/MIME signs no invitation, `unsubscribe` takes no `mailto:` beside its URL, and it writes a
  value as it is, never percent-encoded.
- Writing 25 MiB takes about 100 ms on the runtime's own thread, and dead letters are bounded
  in count, not in bytes.
- A `MailMessage` an app embeds in a job of its own is decoded whole: only the mail queue
  reads its format first.

## 2026-12-25 — the HTML joins the stored mail

`html` is a key beside `text` in the stored format, still `v: 1`: no release had written one
yet. A stored mail holding none is read as before (`mail-is-written-in-html.md`).

## 2026-12-29 — an app's own transport is one line

- **A transport is listed**: `Foo as dyn MailTransport`, or `dyn MailTransport<Newsletter>`,
  takes the place of the one the URL names. The port opts its own default into standing down.
- **It wins over the URL, `file:///` and `memory:///` included**, and each setting nothing then
  reads is said once at `warn`, never refused: one environment serves several binaries. Silent
  where the transport injects `MailConfig`. A `MailTokenSource` beside it is not said, since the
  transport may ask it.
- **`deliver` and `Mailer::send` answer a `MailReceipt`**, which holds the identifier the
  provider gave the mail beside the Message-ID, `backend_id`, the queue port's word.
- **It closes before what it injects**, and what a factory opened over the `Mailer` before it.
- **One that reaches its own `Mailer` is refused**, and one bound for a mailer nobody opens,
  which no other provider injects, is said at `warn`.
- **One sending by another mailer whose `FALLBACK` leads back is not entered twice for one
  mail**, stopped at the send. A refusal at the boot would miss a mailer resolved at run time,
  and take away a fallback that serves the other mailer's own mails.

**Refused:**

- **Standing down as a rule of every default**: it would replace the outbox's store and starve
  the throttler's guard, which takes its store in its factory.
- **A bare `Option<String>` for an answer**, which has no room for a later fact; **the
  provider's identifier in the Message-ID's place**; **one on `PushReceipt`**, answered before
  the mail leaves; **the queue id of an SMTP `250`**, which no standard gives a form.
- **A close order read off what stood in the container when a `register` ran**: it warned on
  correct code. A value a `register` built says nothing, so one that sends in its close is
  queued by `provide_factory_after::<_, (Mailer,)>`.
- **A provider's transport, a generic HTTP one, a kit**, still: a contract and an example.

**Limits:** no real provider was sent any mail by the example, whose API is Mailpit's.
