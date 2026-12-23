# A mail goes to another server only when no reader can have it

2026-12-23. One server down stops every mail, and a newsletter's complaints cost a password
reset its delivery. Both are answered by a second mailer, told apart by a marker
(`named-instances.md`), and by one naming another. Decided on Correctness: no failover
delivers a mail twice.

**What holds:**

- **A mailer is a server, a sender, a signature, a pool, and a queue of its own**, its
  variables under its marker's name. Nothing is inherited: a password read by a server it was
  not set for is a leak.
- **`FALLBACK` names one mailer, and that one its own next.** The boot refuses a name no
  opened mailer carries and a chain that never ends. `default` names the default mailer.
- **The next server is asked only where the mail cannot have been taken**: the server could
  not be used, or refused it for now. An answer lost, a bound over or a panic asks none.
- **The mailer's own server alone decides.** Its refusal for good is the mail's, a
  fallback's asks the next one, and the caller reads the first server's error.
- **One wait covers every server asked**, so a caller waits no longer for having a fallback.
- **A server that could not be used is asked last**, for five seconds doubling to a minute.
  Only what the server did makes it rest: a mail that ran out of time says nothing of it.
- **Queued mails take one connection fewer than the pool holds.** With one connection the two
  sends share it, which the page and `max_connections` say.

**Refused:**

- **`resilience`'s breaker**: it refuses a call where a mail must still be tried, and it is a
  policy an app writes around its own code.
- **Waking the mails that wait for a connection when a server rests**: each reads it when its
  turn comes, for one lock less.
- **Resting a server whose connections are all busy**: it works.
- **Refusing at boot a pool of one that sends and drains**: it took a walk of the fallback
  chain and of the providers that inject a mailer, for one value an operator sets by hand.
- **Spreading mails over several servers**: it takes a server's own knowledge of its load.
- **A setting read from the default mailer when a named one leaves it out**: the sender, the
  key or the password would be another's.

Held by the suites of `crates/nest-rs-mail/tests/integration/`, `carrier.rs` first.
