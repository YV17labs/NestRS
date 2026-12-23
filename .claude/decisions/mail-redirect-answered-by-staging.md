# A staging deployment says where its mails go

2026-12-23. Staging runs on a copy of production's accounts, and its first scheduled task
writes to real people. Nothing in the app's code is wrong, so nothing but the deployment can
say it. Decided on Security: safe by default, and an opening is a visible line.

**What holds:**

- **`REDIRECT_TO` is one address or `none`, and staging must give one of the two.** The boot
  refuses silence there, and says the answer once: `none` at `warn`.
- **Production refuses an address, an undeclared profile included**: every customer's mail
  would reach one mailbox, and nothing would fail.
- **The envelope changes and the headers do not**, so a tester reads who the mail was for.
- **The redirect is the mailer's a mail was given to**, and follows it to a fallback.
- **The demo's chart refuses the same two at render**, where it can read the value.

**Refused:**

- **Sending nothing in staging**: a mail nobody receives tests nothing, and `memory:///` is
  refused in a deployment for that reason.
- **A list of allowed addresses**: a second grammar, where `none` and a test account do.
- **A default address**: the framework knows none.
- **A header saying whom the mail was for**: its `To` does.

Held by `tests/integration/redirect.rs` and by the chart's `render.sh`.
