# A test runs on a clone of what its migrations make

2026-12-24. A test over the framework's own ORM gets a database of its own without paying for
its migrations: the first test of the day to ask for a list makes that list's template, and
every other one clones it. Correctness decided what follows, then performance, since a slow
test is a defect. `TestDatabase`'s rustdoc holds how a test asks.

**What it guarantees** (`nest-rs-orm/src/testing.rs`,
`nest-rs-testing::__private::on_database`):

- A template bears its name only once it is whole. It is made under the name of its maker's
  clone, and one transaction closes it to connections and renames it, last of all. So the name
  is the proof: a test asks for the clone without looking, and "no such database" sends it to
  make the template.
- Tests asking at once from one URL, in any process, make it once. The making is behind an
  advisory lock on the database that URL names, which ends with its holder: a killed maker blocks
  nobody, and the next test to end drops what it left.
- Two URLs naming two databases of one server wait for no lock of each other's, so each may make
  it. They agree by its name, which the server gives once: the second rename is refused, and that
  maker keeps the whole database it made as its own.
- No other database is asked for. The role needs `CREATEDB` and what its URL already names: a
  server may have no `postgres`, or refuse it. Where the database named is not made yet, the
  session opens on `postgres`, as `migrate up` does to make it.
- A template is named for all that makes it: its owner, the record's own table, and the name,
  the `outside` flag and the way up of each migration, then the server's UTC day. A corrected
  way down keeps it. Two checkouts with one list share it. The day came first until 2026-12-30:
  a checkout older than that locks and sweeps on `postgres`, and knows no name of this shape.
- A template of that name another role made is refused, and named: its triggers would run as the
  tests' role.
- In use means that a living session holds the lock of that name, read from `pg_locks`, which
  shows every database's to any role. A test that ends drops every clone and other day's
  template that nobody else holds, its own clone among them, and no other name.
- The database outlives the app, and goes with it, a boot refused past its build included.
  What is still connected to it is ended.
- An app opens the clone whatever it pins or its test seeds. A builder given two databases
  refuses its boot: the last would win in silence, and the app could run on the developer's.
- A list that fails says the file, the line and the code to every test that asks, and leaves
  no database behind. The runner is not heard in the test's own log capture.
- A test waits at most ten minutes for a template and thirty seconds for the drop. A drop
  that fails is not said: the next test to end does it.

**Where it lives.** In `nest-rs-orm`, behind `test-support`. `nest-rs-testing` is published
and the ORM is not yet, so the harness lends it the order of a boot, and depends on nothing
new. `.database(LIST)` comes from an extension trait until then; the call will not change.

**Refused:**

- **A lock held around each clone.** The server lets them run at once: 64 a second at twelve
  tests at a time, against 41.
- **`STRATEGY FILE_COPY`.** 149 ms a clone, against 17: it takes two checkpoints.
- **`datallowconn` as the proof that a template is whole.** It is a second fact beside the
  name, and the two could disagree.
- **An age past which a database is abandoned, or a table of last uses.** A long test would
  lose its database, and every test would pay a write.
- **The server's `postgres` as where locks meet.** Whatever its URL named, a role that may not
  connect there had no database at all (2026-12-30).
- **Sweeping when a test starts.** It slows what the developer waits for.
- **The crate's version in the name.** It misses a contributor's change to the record.
- **Keeping what the app's `for_root` pins beside the URL.** A test seeds a config whole
  (`.claude/rules/testing.md`).

**What it costs**, measured that day on the dev container's Postgres 18: a clone takes 9 ms
with no table and 15 with a hundred, whatever the number of migrations; a drop 10 to 12. A
test waits 30 to 50 ms for its database, half of it the TLS handshake. The first of the day
adds what its migrations take, and its drop may take a second or more, while the server
flushes new files.

**Known limits:**

- What a migration sets on the database itself, `ALTER DATABASE … SET`, a grant or a comment,
  stays on the template: Postgres copies none of it.
- A role belongs to the server, so the next template of the list meets it: write a migration
  that makes one so that it may already be there.
- An extension whose worker stays connected to the template refuses the clone.
- A template in daily use is made again once a day: Postgres keeps no last use.
- Whoever changes how the runner applies a list, and not the list, keeps today's template:
  drop it.
- The pool settings an app pins or a test seeds are not read, a size of the pool included.
  The environment's are.
- An app that opens no database refuses `.database`, as it refuses any override nothing reads.
- A test whose session is lost, as when the database its URL names is dropped, no longer holds
  its name: another test that ends may drop the database under it, and its next statement fails.
- A list that fails is tried by one test at a time, since no template is left to say so: many
  tests on a slow one wait in turn.
- No test of the suite reaches the two bounds. A waiter and a maker were held at one second by
  hand.
- Postgres alone. MariaDB has no template, and its engine will bring its own way under the
  same call.

## 2026-12-29 — the database of a moment is lent to the draft

Making a database under a name nobody holds, holding it by a lock and sweeping what a killed process
left now stand in `scratch_database.rs`, outside `test-support`: a draft applies the migrations to one
(`a-migration-is-drafted-from-the-entities.md`). Both are named
`nestrs_scratch_…`, and whoever ends sweeps what nobody holds, whichever made it.
