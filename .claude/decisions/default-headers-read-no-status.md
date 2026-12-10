# The transport's default headers read no status

2026-12-09. The transport writes its default headers (`HttpSecurityHeaders`,
`Server`) on every answer that states none of a name, a `304` included.
`DefaultHeaders::fill` takes the header map alone, so no status can be
excepted without changing its signature.

**Why.** A `304`'s fields replace those of the copy a cache stored (RFC 9111
§3.2, §4.3.4), and RFC 9110 §15.4.5 puts on the `304`'s generator the fields
its `200` would send, `Cache-Control` by name. On a `304` stating no header of
a default's name, the transport cannot know whether the `200` stated its own
value or took the default: only the handler holds that. Read by the standard,
a header the `304` does not state is one its `200` does not state either, and
both take the default. Security orders the rest: where a handler states a value
on its `200` and forgets it on its `304`, the stored copy falls back to the
deployment's policy, never past it, and the fix is one visible line on the
`304`. A changed policy — a new `Content-Security-Policy`, a
`Cross-Origin-Resource-Policy` loosened — reaches a copy a cache holds at its
next revalidation, where an exception would keep the old one until the
resource's bytes changed. `Compression` already read a `304` this way.

**Refused**, each tried on the branch that settled this:

- **Skipping `Cache-Control` on a `304`.** It guessed the `200` stated its own,
  and left a copy cached under a policy the deployment has since closed.
- **Only the origin-wide defaults on a `304`** (`Strict-Transport-Security`,
  RFC 6797 §7.1, and `Server`). It made the same guess for the nine other
  names, and a `304` carried fewer security headers than a released version
  wrote on it.
- **Widening an exception to a `204`, a `206`, a redirect or a `HEAD` answer.**
  Each carries, or stands for, a full response (RFC 9110 §15.3.7, §9.3.2), so
  none updates a stored copy alone; every status is filled whole, held by
  `every_status_takes_the_defaults_it_states_none_of`
  (`crates/nest-rs-http/src/edge.rs`).
