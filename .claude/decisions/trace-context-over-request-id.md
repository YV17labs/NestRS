# W3C Trace Context replaced the home-made request_id

The framework's correlation primitive is W3C Trace Context. A homemade
`request_id` answered the question `trace_id` answers, so the two were
duplicates. The three defences offered for keeping it are retired by the
specification: a forgeable inbound id is answered by the spec's *restart trace*
mutation at a trust boundary; the standard needs 16 random bytes and a
`format!`, not an SDK; and a trace-id sorts by time if its bytes do — ours are a
UUID v7's, a conformant trace-id and an ordered UUID whose right-most 7 bytes
still satisfy the `random-trace-id` flag. OpenTelemetry's semantic conventions
have no request-id concept, only the captured header
`http.request.header.x-request-id`, so `X-Request-Id` is upstream data recorded
behind a trusted peer, never an identity.

**2026-10-17 — W3C Baggage beside it.** A job's envelope accepts the W3C
`baggage` key and propagates it, as the specification has a platform pass on
what it does not understand: kept for the attempt within W3C's limits (64
list-members, 8192 bytes), written into every push the attempt makes, dropped
with a `warn` that never quotes it otherwise. Nothing in 7.0 writes baggage
from a request or reads a member, and a value the framework's posture depends
on — the actor, the tenant — is a first-class key, never baggage, since anyone
writing to the queue can forge a member. Reserving the key in the 7.0 wire
format is what lets a later minor add members without a version bump.

**2026-11-08 — the random bytes are drawn, and drawn from the thread.** The
v7 claim above was false for ids minted within one millisecond: `Uuid::now_v7`
reads uuid's shared context, which reseeds a 42-bit counter each millisecond and
increments it within one, in `rand_a` and the top 30 bits of `rand_b`, so the
right-most seven bytes of back-to-back ids carried a count under the
`random-trace-id` flag. A trace id is now `Uuid::new_v7` over a timestamp with no
context: still a v7, sorting by the millisecond, every bit past the timestamp
but the version and variant drawn (74 bits), the right-most seven bytes among
them. Each draw comes from uuid's `fast-rng`, `rand`'s thread-local ChaCha
seeded from the system, a CSPRNG, as W3C asks of the random part, in place of a
`getrandom` call behind a process-wide lock: a request's correlation fell from
1.76 µs to 43 ns, and minting no longer serializes a worker's cores (the
`trace_context` bench in `nest-rs-core`). Refused: the counter kept for strict
ordering within a millisecond, which no backend sorts traces by and which the
flag forbids; and minting from `rand` in the kernel directly, a second generator
beside the one every other UUID the framework mints draws from.

**2026-12-29 — a job's baggage carries its reader's language.** A push made in a language
writes the member `locale` (OpenID Connect Core §5.1's word), and the attempt speaks it. It is
baggage and no first-class key because nothing of the posture depends on it: a forged one is
matched against the app's languages and changes the words of a mail at most. A list already full
keeps its members, which are the producer's, and `WIRE_FORMAT_VERSION` does not move, the key
having been reserved for this.
