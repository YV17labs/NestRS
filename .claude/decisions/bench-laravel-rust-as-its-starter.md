# The benchmark's Laravel Rust is its starter, whole

Settled on 2026-12-22, for the provider the race against Laravel Rust needs
(`bench-reads-a-database.md`). What it is and how it runs:
`bench/contract/CONTRACT.md`, *Runtime posture*.

- **The starter whole**: `laravel/rust` at `2b825621`, on `laravel-rust` 0.5.0, the
  latest stable release that day. Only the files that instruct agents and contributors
  or run CI are left out.
- **No release profile**: the starter writes none, and its Deployment page builds with
  `cargo build --release` alone.
- **A service injected** on T1, T2, T5, T6 and T7, the depth the contract asks of every
  provider.
- **An `.env` made at build**, untracked, its key generated there.

**Refused:**

- **The profile of Laravel's own benchmark**, thin LTO and one codegen unit: beyond what
  their page tells an app to set.
- **A tree trimmed to an API**: ours, not theirs.
- **The `web` group**, where the starter's pages are routed: a session and cookies on
  every tier.
- **Route model binding in place of the service** on T7: another depth than the other
  providers'.
- **A committed key**: a secret in the repository, though it guards nothing here.
- **`env K=V …` in front of `migrate` and `start`**, in place of the `.env` both read: a
  run removes an older binary by the path either opens with, and would leave this one.
- **Their agent instructions**: an agent working in that folder would load another
  project's rules.
