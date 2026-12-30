# The ORM seeds its database: a list of seeders, one transaction each

2026-12-30. An app's `seed` binary fills its database for a developer, a demonstration or a test:
`seed::<SeedModule>()` runs the `#[seeder]`s that module lists, and `TestDatabase::seed` runs the same on
a test's own database. Security decided what is asked before it writes, correctness what a run that
fails leaves, elegance how little is written. No app is handed any of it yet.

The rustdoc of `seed`, of `Seeder` and of `TestDatabase::seed` says what each does.

**What it guarantees** (`nest-rs-orm/src/seed/`):

- **Whose the database is comes first**, asked on a session of its own as `migrate fresh` asks it
  (`migrations-go-up-and-down.md`), its record included: a process that says development over
  production's URL is stopped, and nothing has booted.
- **A run that stops leaves whole seeders.** Each is one unit of system work: what came before the one
  that failed, or that a signal cut, is committed, and running again meets it.
- **The app is closed whatever its seeders answered.** While it boots, it hears the signal itself, as
  any app does; `seed` listens before that boot, and again once it is done.
- **What a seeder `wrote` is counted by its transaction** (`nest-rs-database/src/lease.rs`), level by
  level, so what an undone `atomic` wrote is no part of it.
- **A counted column goes on past the keys a seeder gave.** One statement
  (`identities.rs`) sets each sequence up to the highest key of its column. It runs in the seeder's
  transaction, before its commit: after it, a run killed between the two would leave the next insert to
  fail. It starts from `pg_sequence`: over `pg_class`, the planner may ask `has_sequence_privilege` of a
  table, which the server refuses.

**Refused:**

- **`#[seeder(after = …)]`.** The module's list says the order, as it does of listeners: a second place
  could contradict the first.
- **One named running alone**, as Laravel's `--class` does, over parents that may not be there. The ones
  before it write nothing the second time.
- **One transaction for the whole run.** A failure in the last would undo what every other wrote, and
  hold its locks until then.
- **Moving a sequence at each insert.** Beside another session's `nextval` it could take it back.
- **Moving only what a seeder wrote by hand.** Telling which costs a rule to know, and 300 tables take
  16 ms.
- **Importing `DatabaseModule` in each `SeedModule`.** Every one would.

**Known limits, and what closes each:**

- A table whose keys are given by hand and counted by one same seeder: a counted key may meet a given
  one, since the sequence moves as the seeder ends. Two seeders, or every key by hand.
- A sequence whose `MAXVALUE` a key given by hand passes fails the seeder, in the server's words.
- A signal as a `COMMIT` is on its way says the seeder was stopped, and its rows may be there: running
  again meets them.
- MariaDB's counter goes on by itself (`ROADMAP.md`, item 12), so the statement is PostgreSQL's alone.
- Made-up rows are the factories', which come next, and the CLI's `db seed` and `g seeder` come with
  the first app handed the ORM (`ROADMAP.md`, item 11).
