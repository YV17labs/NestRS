# The access line and the request's span name the client's address and user agent

The owner's decision of 2026-12-30. **It is permanent: no change takes either
off the line or the span without the owner's own word.** `AGENTS.md` holds it as
a hard "no".

7.0 had taken the address off every line and span, as personal data
(`9e3db06b8`), and the user agent off the line, as free text a client writes
(`c3fe025ef`). This reverses both: without them nobody traces an attack, or a run
of failed sign-ins, back to where it came from.

What was read that day, each for what it is:

- **The law, GDPR**: an IP address is personal data (recital 30), and processing
  strictly necessary and proportionate to network and information security is a
  legitimate interest (recital 49). Nothing in it forbids the line; it asks that
  the data be kept for a limited time.
- **A regulator's recommendation, CNIL's deliberation 2021-122**, not binding:
  keep access logs six months to one year in general. It does not name the
  address.
- **An industry specification, OpenTelemetry's HTTP semantic conventions**,
  stable: `client.address` and `user_agent.original` are recommended on a server
  span, the address being the original client's behind every proxy where it is
  known, the immediate peer's otherwise.
- **A guide, OWASP's Logging Cheat Sheet**: record the source address, consider
  the `User-Agent`, sanitize what a user wrote against log injection and bound
  its size.
- **Common practice, no standard**: Apache's combined log format holds both.

What is written:

- **`client_ip`**, on every way a request's line is filed, and `client.address`
  on its span: the client as `ClientIp` answers it, so a forwarding header is
  believed from a trusted proxy alone. No peer, no field: never `0.0.0.0`.
- **`user_agent`**, on the same lines, and `user_agent.original` on the span: at
  most 512 bytes, cut on a character, bytes that are no UTF-8 replaced. The
  formatters escape it, as every value. No header, no field.
- **A guard's denial of a request says `client_ip`** too, the rate limit's among
  them, read as the access line reads it: behind a trusted proxy that named no
  client, both say the proxy's. A guard reads the two apart, `Peer::address`,
  never a proxy's own, and `Peer::proxy`, so one admitting an address admits no
  caller for its proxy's. Every other line filed inside the request joins the
  access line by its `trace_id`.
- **A refusal no access line joins names its client itself.** The CORS policy
  answers in front of the request's trace: its refusal says both fields, read as
  the access line reads them. A connection dropped before its request was read,
  or cut off, says `client_ip`, its peer, and so does an HTTP/2 stream cut at the
  send deadline. A preflight gets no access line. One refusal still names nobody:
  h2 answers a header list past its cap `431` by itself, and files no line.

What stays refused, on the rule of `payload-never-quoted.md`: the query string,
the `Referer` and any other header, on the line; the address on the lines of a
unit a request carries, which join it; and the address in the key a rate limit's
bucket leaves the process under, a pseudonym.

Refused with it:

- **A setting for either field.** `<PREFIX>_HTTP__ACCESS_LOG=false` silences the
  line, and how long a line is kept is the deployment's.
- **A truncated or hashed address**: it names a crowd, or nobody, and answers no
  attack.
