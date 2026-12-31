# An app does not start on tables that are not what its entities say

2026-12-24. An entity says what a table is, and until now nothing read the table: a column of
another type failed the first request that met it, and a missing unique index let a duplicate
in. The pool's proof at boot now reads the catalog and compares it with the entities of the
modules the app imports. Correctness decided what follows, then simplicity. Nothing public
names any of it until apps are handed the ORM.

**What it guarantees** (`nest-rs-database/src/`: `table_shape.rs`, `difference.rs`,
`entity_proof.rs`, `engines/postgres_catalog.rs`):

- One description of a table, `TableShape`, made from the entity on one side and from the
  catalog on the other, and one function, `differences`, that compares the two and answers
  values. The refusal and the lines are written from them, and the draft of a migration will
  be.
- What refuses the boot is what no deployment means: a table, a column, a label, a unique index
  or a foreign key missing, a view or a foreign table in its place, another type, a null no field
  reads, a column the role may not read, one the database computes and the app gives, and one an
  insert leaves to the database that nothing fills: no default, its domain's included, no
  identity, no trigger run before each row inserted.
- The refusal names each at once, a line each, since each turn costs a deployment; the
  wiring's own, met at a desk, are one at a time (`boot-refusal-order.md`). On a database
  holding none of the tables it says the command, and no list. A missing table is said with the
  schemas it was looked for in, so one the role may not enter is seen missing from them. What
  whoever creates a type chose, its name, is escaped (CWE-117).
- What a deployment may mean is said at `warn` and passes. A migration runs before the binary
  that knows it, so what the table has and the entity does not know refuses nothing: a label, a
  column an insert will lack, a `deleted_at` no entity reads; one an insert may leave out
  passes in silence. A migration in two releases ends on a column never null, which the pods
  still serving read behind an `Option`. An operator may withhold a write: `INSERT` is asked of
  each column the entity names, since an insert may name any, and `UPDATE` of any. A default the
  field does not say, `#[column(default)]`, may be the next release's, and until then a field left
  `None` is a null, or is refused in a column that takes none, `NOT VALID` or not. `DEFAULT NULL` is
  no default, whatever the type. A foreign key no relation says of a column the entity reads, the
  tenant's apart, may be the next release's too: until then what a write gives it is held to no one's
  rules (`the-orm-holds-every-row-to-its-caller.md`). And a plain index missing is slow, not wrong.
- An app that worked starts again after a rollback, a restart or a scale-up. So two more are said
  and pass: a `unique` whose only index holds the live rows, where the entity knows no
  `deleted_at`, and a foreign key that deletes otherwise than the relation says. A missing
  foreign key is refused.
- An app starting while `migrate up` runs waits for it, the connect timeout at most, and is then
  refused saying that a migration still runs. One whose tables are already right starts at once,
  unless the run is altering one of them.
- A computed column is stored or virtual as its field says. One computed as it is read that no field
  says so is refused, since it may fail a statement on a row its caller may not know of
  (`the-orm-holds-every-row-to-its-caller.md`). The reverse loses an index, and passes.
- A table any other session holds, a `VACUUM FULL` or another tool's migration, is waited for as
  well, and so is an answer that does not read, which a column dropped as it is read gives. Each
  wait is said at `warn` with what it is for. The pool's proof and this one share one connect
  timeout.
- Nothing another role left on the app's `search_path` is called (CVE-2018-1058). The text keeps
  the path, sets it to `pg_catalog` for its transaction, and finds a name with no schema by what
  it kept. A run of migrations writes `pg_catalog.` before each name instead: an event trigger
  of the app's runs under the path its statements see.
- An app a test boots on a clone of its migrations is held the same way, so a suite finds a wrong
  entity (`a-test-clones-its-database.md`).
- An entity belongs to the innermost module whose folder holds it. An app that links a module it
  does not import is not held to its tables, and an entity in no module's folder is named at
  `warn`.
- The names of the schema leave the catalog, an enum's labels among them, and no text of a
  default, a check, an index's condition or a generated column: each may hold a value.
- It is one exchange whatever the number of entities. Measured that day over TLS on the dev
  container's Postgres 18, in a new session: 2 ms for five tables, 6 for fifty, 21 for two
  hundred, the path's rule adding under 2 since. The handshake before it takes 14.

**Refused:**

- **`information_schema`.** It hides what the role has no right on, so a missing right would read
  as a missing table.
- **A switch that turns it off.** The one app to need it reads through a role that writes
  nothing, or writes one table by inserts alone, and it starts.
- **Refusing a role that may not write.** An entity does not say which writes its app does.
- **Refusing a `deleted_at` that no entity of the table reads.** The pods already serving would go
  on, and none of them could start again: the release could not be undone. Where another entity
  reads it, the app disagrees with itself, and is refused.
- **Listing entities in `providers`**, which holds what is injected; **every entity linked**,
  which would hold an app to the tables of modules it never imports.
- **Waiting in the server for the migration's lock**, or for a table it alters, which
  `pg_get_expr` does. A waiting session holds a snapshot, and the run's
  `CREATE INDEX CONCURRENTLY` waits for it for ever (`migrations-go-up-and-down.md`); and an app
  that waits there is told only that the database does not answer. Whoever holds the table, the
  reading gives way after a millisecond and is asked again.
- **Passing a table keyed by more than the entity says.** A table in partitions holds no unique
  index on `id` alone, so nothing stops two rows of one `id`. The way out is the entity's: both
  columns `#[column(key)]`.
- **Reading the lock and the tables in one statement.** Its snapshot is older than what it reads
  of the lock, so a run ending between the two would be taken for one that never came. They are
  two statements of one exchange, the lock first.
- **A check of its own for each thing that may differ.** What an entity comes to say goes in both
  descriptions, and is compared there.

**Known limits:**

- Once the app runs, a change of the schema is met by the statement that meets it
  (`the-orm-types-its-entities.md`).
- A migration run by another tool holds no lock the app knows, a replica shows none of its
  primary's, and an app that starts before its migration does not wait for it: each is refused,
  and its supervisor starts it again.
- A run that starts between the two statements, about a millisecond, is not seen, and the app may
  be refused in the middle of it.
- A rename carried by a view of the old name, which serves the pods of the last release, refuses
  them once they start again: an entity reads a table. That release is then neither scaled up
  nor rolled back to, which is what the check costs there.
- The app's own queries run on its path, and an operator or a function another role created there
  may stand in for the server's. Postgres 15 and later let no other role create in `public`; an
  older database upgraded in place still may.
- Not compared: a check, what a default gives, a sequence, what a trigger does, a policy, a
  partition; the method, the collation and the name of an index; whether a foreign key was
  validated or is enforced.
- An entity of a module the app does not import is not compared, even where a relation of one it
  does import points to it.
- A second entity of a table may leave out the `updated_at` another one says: its updates stamp
  nothing, and nothing says so.
- A domain over an enum is refused by its name. One over a domain is read by its base, but a
  `NOT NULL` said by the inner one alone is not seen: the column reads as one that may be null.
- It was not run behind PgBouncer. The statements go in one message, prepare nothing and set
  nothing past their own transaction, so one connection of the server runs both.

## 2026-12-25 — what `Repo` asks of the entities of one table

Two disagreements more refuse the boot, each naming both entities, since a row would answer to one
and escape the other: an entity that marks no tenant on a table where another marks one, and two
that say a different `on_delete` for one key. One thing more is said at `warn`: a relation's key
whose only index holds the live rows alone, since emptying it, erasing and restoring look among the
deleted ones.

The limit on the app's search path narrows to what the app writes itself, its own texts and its
triggers: a statement of the ORM names the schema of each operator and function it calls
(`the-orm-holds-every-row-to-its-caller.md`).

## 2026-12-29 — the draft of a migration is written from the same comparison

`nestrs g migration` drafts from `differences` (`a-migration-is-drafted-from-the-entities.md`), so a new
variant of `Differing` does not compile without what the draft writes for it, and the boot's refusal
names that command. A `NOT ENFORCED` foreign key no longer counts as one that holds: Postgres checks
nothing by it. Whether one was validated is still not compared, since it holds every new row.

The texts of defaults, of indexes and of keys do leave a catalog now, that of a draft's scratch
database alone, which holds what committed files made and no row of anyone's.

## 2026-12-30 — what a relation goes by

Three more refuse the boot, each naming the relation and the line that corrects it: a `HasMany` or
a `HasOne` that no relation of the other entity answers, by that key and to that column; a `HasOne`
with no order whose key several rows may hold; and a relation pointing to a column that is not
unique over every row, deleted ones included, since a foreign key is held to those too
(`the-orm-loads-its-relations.md`).

## 2026-12-30 — a column is of the size its field says

A field says a length, or a precision and its scale (`the-orm-types-its-writes.md`), and `TableShape`
holds one on both sides. It was refused at first, for want of a word to correct the entity with.

- A column that rounds what its field takes refuses the boot: it has a scale, and the field says none,
  or a larger one. No deployment means a price changed in silence, and one line corrects it. A write
  holds its value to what the field says, so a column that holds less is what is left to refuse.
- Any other difference of size is said at `warn`, one line an entity: an app with three hundred
  undeclared `varchar(255)` would read nothing else. The server refuses such a write by its code, but for
  the spaces a text ends with past its length, which it cuts; and a length changes over two releases,
  the column first where it grows, the field first where it shrinks.
- A column the database computes takes nothing, so its size is said and refuses nothing.
- A size a domain says is the column's own, and so is that of the domain it is over. The catalog says a
  length and a precision as numbers, and no text of the type.

**Known limits:** not read are the size of a list's items and the precision of a time, so a number
rounded in a list is rounded unsaid. A `numeric` whose scale is
under zero, or past its precision, refuses the boot and has no word: its column is altered.

## 2026-12-31 — what a link goes by

A `BelongsToMany` names two columns of a third entity, and two more refuse the boot. Each of the two is
pointed to the key of its row by a `BelongsTo` that entity declares, in the sentence of a `HasMany` that
nothing answers. And a key or a unique index tells one pair from another, by the two columns and those
the relation's filter holds to one value, or a row would be answered as many times as it is linked
(`the-orm-links-its-rows.md`). The draft of a migration writes nothing for either: the entity is what is
corrected.
