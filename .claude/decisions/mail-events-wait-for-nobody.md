# What became of a mail is told, and nobody waits for who hears it

2026-12-23. An app keeps a bounce count or marks an invitation sent, and could read it off
no line. The event bus tells it: `MailSentEvent` and `MailFailedEvent`, under the feature
`events`. Decided on Correctness: a listener never has a mail sent twice.

**What holds:**

- **Told by the process that ended the mail**, once: at the answer of a mail sent at once,
  and for a queued one where no attempt follows.
- **The listeners run on tasks of their own, under the sender's scope and on the pool.** In
  its transaction, a rollback would drop the event of a mail that left.
- **Nobody waits**, neither `Mailer::send` nor the job. A shutdown gives them three seconds,
  then says so at `warn`.
- **A mail that a listener of these events builds, stores or sends tells none**, the mark
  travelling in the stored mail: SMTP reports no failure of a report (RFC 5321 §6.1).
- **The event holds the mail's type, its Message-ID and whether the refusal is for good**,
  never an address.

**Refused:**

- **Waiting for the listeners in the send or in the attempt**: a slow one outlives the job's
  bound, whose next attempt sends the mail again.
- **A seam of the queue's running work once a job is acknowledged**: a second way to end a
  job, in the port, for one caller that needs no order with the acknowledgement.
- **A depth counter, a boot refusal, or baggage**, to stop a listener's mail from telling:
  the first allows the loop a while, the second reads no body, and baggage leaves the
  process and is forged by whoever calls it.
- **Replaying a listener a killed process ran**: the bus is in process and promises none
  (`listener-transaction-of-its-own.md`). What must not be lost is a job it pushes.
- **An event at each failed attempt of a queued mail**: the queue files that line.

Held by the integration suite of `crates/nest-rs-mail`.

## 2026-12-29 — the event holds the provider's identifier

`MailSentEvent::backend_id` holds what the provider's API named the mail by, which its webhooks
repeat and which names no one. A queued mail's is read there, its push having answered long
before.
