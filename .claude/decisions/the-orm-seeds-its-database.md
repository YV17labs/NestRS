# The ORM seeds its database: a list of seeders, one transaction each

2026-12-30. An app's `seed` binary fills its database for a developer, a demonstration or a test:
`seed::<SeedModule>()` runs the `#[seeder]`s that module lists, and `TestDatabase::seed` runs the same on
a test's own database. Security decided what is asked before it writes, correctness what a run that
fails leaves, elegance how little is written. No app is handed any of it yet.

The rustdoc of `seed`, of `Seeder` and of `TestDatabase::seed` says what each does.

**What it guarantees** (`nest-rs-orm/src/seed/`):

- **Whose the database is comes first**, by the reading `migrate fresh` makes
  (`migrations-go-up-and-down.md`): a process that says development over production's URL is stopped, and
  nothing has booted. The highest environment the records of every schema say; one another role made is
  not read, and leaves a doubt. It is asked again before the first seeder: production's first migration
  shows its record as it ends, which the boot waits for.
- **One run at a time**, by the code that holds `migrate`'s lock (`migrations/lock.rs`), on a session
  that does nothing else: two pods starting at once each counted no customer, and wrote them twice. The
  number is another than `migrate`'s, which an app that boots reads as a migration running. Where the
  server ends that session alone, another run may begin, so each seeder's transaction holds a lock of
  its own: two never run at once, whatever run they are of.
- **A module's imports come first**, as NestJS builds them: a feature's rows point to those of the
  features it imports. Within a module, its `providers` say the order.
- **A run that stops leaves whole seeders.** Each is one unit of system work: what came before the one
  that failed, or that a signal cut, is committed, and running again meets it.
- **A signal cuts what a seeder does, never its commit**: it is raced inside the unit, so a `COMMIT` on
  its way is heard, and the seeder counted.
- **The app is closed whatever its seeders answered.** While it boots, it hears the signal itself, as
  any app does; `seed` listens before that boot, and again once it is done.
- **What a seeder `wrote` is counted by its transaction** (`nest-rs-database/src/lease.rs`), level by
  level, so what an undone `atomic` wrote is no part of it.
- **A counted column goes on past the keys a seeder gave.** One statement (`identities.rs`) does it for
  each table the transaction inserted into, which PostgreSQL's own counts say: no other table is read,
  so one restarted by hand, widened, locked or out of reach stands as it is. It runs before the commit:
  after it, a run killed between the two would leave the next insert to fail. It counts by `nextval`,
  which takes back nothing from a session counting beside it. Past 100,000 of them it uses `setval`,
  which could: only where the others counted those 100,000 between its read and its set. A role given
  `USAGE, SELECT`, the usual grant, may count and not set: it counts as far as a million, half a second,
  and past it a `warn` names the table, whose counter meets the key after as many rows.

**Refused:**

- **`#[seeder(after = …)]`.** The module's list says the order, as it does of listeners: a second place
  could contradict the first.
- **One named running alone**, as Laravel's `--class` does, over parents that may not be there. The ones
  before it write nothing the second time.
- **One transaction for the whole run.** A failure in the last would undo what every other wrote, and
  hold its locks until then.
- **Moving a sequence at each insert.** One statement a table is enough, once the seeder is done.
- **Asking which keys were given by hand.** Telling costs a rule to know, and a table whose keys were all
  counted is left where it stands.
- **Importing `DatabaseModule` in each `SeedModule`.** Every one would.

**Known limits, and what closes each:**

- A table whose keys are given by hand and counted by one same seeder: a counted key may meet a given
  one, since the sequence moves as the seeder ends. Two seeders, or every key by hand.
- A server set to `track_counts = off` says of no table that it was written, so no counter moves. It is
  on by default, and autovacuum needs it.
- A sequence no column owns, and one two tables count by: `Seeder` lists what is left alone, and giving
  no key of such a table by hand closes it.
- MariaDB's counter goes on by itself (`ROADMAP.md`, item 12), so the statement is PostgreSQL's alone.
- Made-up rows are the factories', which come next, and the CLI's `db seed` and `g seeder` come with
  the first app handed the ORM (`ROADMAP.md`, item 11).
