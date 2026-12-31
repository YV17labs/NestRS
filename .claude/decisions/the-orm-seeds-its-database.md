# The ORM seeds its database: a list of seeders, one transaction each

2026-12-30. An app's `seed` binary fills its database for a developer, a demonstration or a test:
`seed::<SeedModule>()` runs the `#[seeder]`s that module lists, and `TestDatabase::seed` runs the same on
a test's own database. Security decided what is asked before it writes, correctness what a run that
fails leaves, elegance how little is written. No app is handed any of it yet.

The rows it makes up are its factories': `#[factory(Post, author = UserFactory)]` makes valid ones from
one `definition`, with the parents they need, in one tenant, in a seeder and in a test.

The rustdoc of `seed`, `Seeder`, `TestDatabase::seed`, `#[factory]` and `Fake` says what each does.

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

**What a factory guarantees** (`made` runs through `told.rs`, `making.rs` and `graph.rs` there):

- **A definition answers a `New…`**, so a new required column stops the factory's file from compiling.
- **The same names make the same rows.** A row comes from SHA-256 of who makes it, the seeder or the test
  running, its table, the number of the call and its place, never from a counter of the process: a test
  replays alone what it did in the suite, and a seeder finds its rows again. Raising a count adds rows
  and moves none; `past_days` alone counts back from now.
- **One tenant a call**, parents included, which Laravel leaves to chance. What was given says it, a key
  before a new row; it is compared before anything is made, and each row again once `.each` has spoken.
- **A seeder's factory finds its unique key itself**: the row's key where each says it whole, else the
  first `unique` each says with no null. One named as a parent has no place to say `.or_existing(…)`.
  Where neither is said it is refused, since each run would add the rows once more. A row met is refused
  where it holds another tenant, parent or unique column than its call was told: a loop over users that
  gained one would otherwise answer each the posts of the one before. Any parent of an `.among` will do,
  since a user who signs up moves the turn of all.
- **It is always unscoped**, and says so nowhere: it is no caller. What a role may create is proved
  through the service.
- **Nothing made up reaches anyone.** `Fake` is ours over the crate `fake`, whose types appear nowhere,
  since it breaks yearly. Its telephones could be someone's, so ours are written here.
- **Factories are behind the feature `seed`**, which a serving binary built by itself does not turn on, and
  which `cargo build --workspace` turns on for all. A factory called in a handler writes, no grant asked.

**Refused:**

- **A parent for every relation, unasked.** The attribute names those a row cannot be without; an
  optional one is a state, `self.set(Post::editor, UserFactory::new())`.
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
- A factory's call added before another of the same table gives new keys to that one's rows: add it
  after, or start again with `migrate fresh`. Two calls at once are numbered as they are polled, and one
  in a task the test spawned counts from none, under the runtime's name.
- A row whose code changed stays as a run before wrote it, and one deleted since fails the seeder. So
  does one the app changed in a column its call sets, or whose parent an `on_delete = set_null` emptied.
- Rows found by a pair, as a link is, may gain some once a list of `.among` grew.
- A page of no org written by a user of one is not a factory's to make: `NewPage { … }` is.
- A factory makes no children with their parent, nothing after a row, and no row it does not insert: the
  children take it by `.set(Post::author, &user)` or `.among`, and `NewPost { … }` is the last.
- A new version of the crate `fake` may change a value, never a `Uuid` key; where the database counts the
  key, the rows found by a `unique` are written again if that value changed. It speaks English alone.
- The CLI's `db seed`, `g seeder` and `g factory` come with the first app handed the ORM (`ROADMAP.md`,
  item 11).
