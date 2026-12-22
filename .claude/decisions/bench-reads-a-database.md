# The benchmark contract reads a database the harness makes

Settled on 2026-12-22, the owner having asked for the race against Laravel Rust
(`ROADMAP.md`, § 3, *Laravel Rust*), whose own benchmark reads one. T6 answers a list with its
relation, T7 one row by its key (`bench/contract/CONTRACT.md`, *The database*).

- **The harness composes the one URL**, `sslmode=verify-full` and the authority's file
  in it: no setting weakens it, and no provider is measured over another transport.
- **What a result says of the server is read from it**: its version, its connections'
  encryption and its cores, compared with what the operator declared. The gate counts
  those connections after a burst, against the pool.
- **One `dataset.sql` fills every provider's tables**, and the goldens are derived from
  its formulae, so no provider's answer is another's reference.
- **One app per provider serves every tier**, as a product would.
- **nestrs reads as a visitor, behind `AuthzGuard`**: each route declares its read, so
  every query carries its scope, though the contract holds no account.
- **NestJS reads through `@nestjs/drizzle`**, the package its Drizzle page shows, on the
  release candidate that page installs.

**Refused:**

- **Chirper's page envelope and its count**: one framework's pagination imposed on the
  others, and a second query on every request.
- **A second app per provider for the database tiers**: every provider doubled, to
  measure an app nobody ships.
- **An authentication guard over an invented key**: a credential the contract has no
  use for.
- **A seed per provider**: as many places for the rows to differ.
- **A URL or a TLS setting per provider**: a comparison of two transports.
- **A core set declared and not checked**: it proves nothing of the run.
- **Dropping a `bench` already there**: it is another run's, or not ours to delete.
- **A compose file of the bench's own**: the dev container's Postgres is the server.
- **The singular table names and the soft delete `nestrs g` writes**: one schema serves
  every provider, and no tier deletes, so the delete's filter would cost nestrs alone.
- **TypeORM first**: a second NestJS provider under the same contract, should the choice
  of Drizzle be contested.
