# A migration is drafted from the entities, and what may lose a value is asked

2026-12-29. A developer who changed an entity wrote its migration by hand, and the boot told them
what they had missed. `nestrs g migration <name>` now writes the files: what the entities say and no
migration makes. Correctness decided what follows, then security, since a file drafted wrong
destroys what no `down` gives back. `draft`'s rustdoc holds its words and its codes. Nothing public
names any of it until apps are handed the ORM.

**What it guarantees** (`nest-rs-orm/src/draft/`, `scratch_database.rs`,
`nest-rs-cli/src/commands/generate/draft.rs`, `migration_list.rs`):

- It depends on the repository alone: the migrations listed, applied to a scratch database, and the
  entities linked in the app's `draft` binary. The developer's own database is neither read nor
  changed. An environment that says staging or production, by whichever variable the prefix makes, is
  refused by the command before it builds and by the binary before it dials.
- Its database is its own and leaves with it: a list that changes at each draft has no use for a
  template. On 100 migrations it is made in 0.2 s, where a template takes 0.7 s and 0.05 s a clone.
- What differs is what the boot says differs, `differences`, and a new variant of `Differing` does not
  compile until the draft answers it. After the last statement it answers what the draft said it left,
  and nothing else: a second draft of the same entities writes nothing.
- It never says that the two agree. What it compares and the boot does not is a default. What it
  leaves is listed as not compared: a size its fields do not say, a default they do not say or say in
  two ways, an index's method, its collation or operator class, `NULLS NOT DISTINCT`, an expression.
  Those of the tables it changes are listed and the others counted, for an app has as many as it has
  columns; a draft that changes nothing lists each.
- Labels an enum orders otherwise are listed too, and `--reorder` makes the type follow. It was a
  question first, wrongly: no condition of the ORM compares two labels and no query orders by one,
  while the question stopped every draft until it was answered again.
- No file is written while a question stands, an answer is refused, two entities disagree, a relation
  is to be corrected in its entity (`the-orm-loads-its-relations.md`), the server is lost or a signal
  came. The command dates the files after the last listed, lists them and writes
  them at once, or none.
- An entity with no table, where tables stand that no entity says, is a question, whatever their
  columns, for one renamed with a column of its own would be left aside with its rows; each way says
  how many of them match. It is asked of the new table, which `--new` answers once: the others may stay
  for good, and one question for each came back at every new table. So are a column gone beside a missing one, of its type or not; a type and a label; a field
  that took the name of one that went; a required column nothing fills any more; and a plain column
  whose field is computed now, whose values leave. Each is printed at once, with the flags that answer it.
- The command printed to be pasted leaves in place all that may be: a rename or a drop in it would
  be a guess one paste away.
- What destroys is written where `--drop` names it, and nowhere else. What no entity says and no
  answer drops stays, and is listed with what it still does. So is a foreign key no relation
  says, which the boot tells too: no one's rules hold what a write gives it. Neither SeaORM's record
  nor a check or a view is ever mentioned; a trigger is, where it may fill a column the table does
  not.
- A foreign key points to the column its relation names, and is added once an index holds that one
  unique.
- What holds another leaves before it, in whatever order the drops are named: a key before the index
  and the columns it stands on, a column before its type. Where nothing says that it leaves, the
  refusal names it.
- A constant said for a column is the default of its table. One said for a group stays Rust's: a group
  is one value, and a default on each of its columns would fill a part of one.
- A default that is another than the constant is set to it, Postgres saying on the scratch database how
  it prints the constant. The boot stays silent: an insert writes the constant itself, so the table's
  own harms no write of the app.
- A default an insert writes a null over is dropped, unless another entity of the table leaves the
  column to it. It holds no value of anyone's, and its way down puts it back.
- Every statement of a file ran on the scratch database after those before it, and so did its way
  down, then its way up again. A way down Postgres refuses becomes a line to write that says so.
- A change of type is written where every value is kept or the statement fails whole. Any other is a
  line to write, with its reason. What foreign keys join changes in one file, the keys dropped and
  added back `NOT VALID`, then validated in the next: Postgres would read each table whole for a key
  that stands. A column a sequence of its own fills takes the sequence along: the
  sequence of a `serial` stops at 2,147,483,647 whatever its column became. An identity whose key is no
  integer any more is none.
- A table is written again once for all that is done to a type: each column that stores it, each label
  dropped and the new order are one statement a table.
- A file names each table it holds and for how long, and each function whose source holds a name it
  takes away: Postgres reads that text when it runs, and no trigger fires on empty tables. The line
  printed names them too, and says that `down` needs them as they were. A view, a policy and a computed
  column it holds by itself.
- What cannot be undone says so where it is printed, before it is applied: no `down` passes it, so
  neither does one of a file drafted before it.
- Nobody waits for what reads a whole table. An index of a table that stood is built `CONCURRENTLY`,
  alone in its file, before the one it replaces leaves. A foreign key and a `NOT NULL` are added
  `NOT VALID`, which holds every new row, and validated in the next file, which reads the table under a
  lock its readers and writers do not meet. A table the draft creates says them inline.
- A required column with no constant is added, required, filled and validated, in that order: a release
  still running writes rows while the others are filled, and one it left null would refuse the last
  file each time. It is refused those inserts instead, and its updates of a row not filled yet; the file
  says so, and that two releases, the field an `Option` in the first, have nothing refused. The one to
  fill is a line for the developer, and says that `#[column(default = …)]` does it in one file where
  one value is right for every row.
- A name or a label never leaves its line in a comment or a sentence, no function an entity names as a
  default is called, and nothing left on the search path is called by a statement of the draft's own
  (CVE-2018-1058).

**How it is held.** `tests/e2e/draft/` names each case. Beside it, two schemas are drawn at random, the
second by one to eight edits of the first; each is drafted, answered at random, applied, undone and
applied again, and `pg_dump` compares the result with a new database made whole. It found what no case
named, each of them what stood in the way of a drop. How many times a table is read is counted on forty
of them, and no time is.

**Refused:**

- **Parsing the sources.** An alias, a constant or a macro would be read wrong in silence. rustc alone
  reads an entity, so the draft runs in a binary of the app's.
- **`migrations` depending on `features`**, since it ships as the `migrate` container; and **a crate
  under `target/`, a cargo feature, an example or a word of `seed`**, each of which hides what runs.
- **Reading the developer's own database**, or comparing with one made from the entities: the first
  drafts what they did by hand, the second cannot say what to write.
- **Dropping what no entity says**, or guessing a rename. TypeORM renames where one column fits, and
  the guess is a column of values lost.
- **One value asked for every row of a required column**, as Django does: it is wrong for an `org_id`,
  and the default says it where it is right.
- **One `ALTER TABLE` for several differences**, where one refused takes the others, and **one file for
  add, fill and require**, where the table is held from the first line to the last.
- **`uuidv7()` as a default**: the key is minted by the insert.
- **A default's text in the boot's reading.** This entry refused at first to compare a default in the
  draft alone; the boot has nothing to say of it, and the draft is where the table is made to follow.

**Known limits:**

- The app has to compile first, and a line still to write has to be written before the next draft.
- The migrations listed are not squashed, and a list of SeaORM's is not taken over.
- A change of type rewrites the table under a lock: on a large one, add a column, fill it by a job
  and drop the old one, over two releases.
- A changed primary key is a line to write.
- A key that changes type holds every table it joins while they are written again, and says which.
- A function is searched for a word, not read: it may be named for a word that is another thing, and
  one that makes a name out of pieces is not found.
- A field that took the name of another of the same type is not seen: the column is the same to
  Postgres. The old name is listed as kept, and `--drop post.note --rename post.note_ref=note` says it.
- A column, a type or a label that is kept is asked about again beside each new one it may be.
- Two columns of a table that change type apart, no key joining them, write it again twice.
- Rows that break a change are met by `up`, not by the draft: the file says which.
- A `NOT NULL` and an identity's sequence keep their first name after a rename, and an emptied schema
  stays.
- An entity declared in an app's crate is seen once `draft.rs` names that crate too.
- The role needs `CREATEDB`, and a URL of production in a shell whose environment says development
  makes the scratch database there: it makes and drops only `nestrs_scratch_…`. One a signal stops
  while it applies the list leaves that database to the next draft or test on the server.
- A draft reads again, after each statement, the tables it held a lock on: Postgres changes none
  without, be it one that inherits or that a trigger reaches. What says no lock, a statement outside a
  transaction or a label, is met by the whole reading that ends it. 300 tables take 11 s and 600 take
  28, where a whole reading after each took the first 64. It is refused past ten minutes.
- Not run: PgBouncer, a managed server, a `draft` binary linked on macOS.

## 2026-12-30 — a size is drafted once a field says it

A table or a column the draft makes has the size its field says, or that of any entity of its table,
and one that differs is made the field's (`the-boot-holds-entities-to-the-schema.md`).

- A longer length, and a larger precision of the same scale, write no row again, and keep each index of
  plain columns. Postgres still builds again one with a condition or an expression, a live unique index
  among them, and holds each check to every row, all under the statement's lock: the file says it. Two
  million rows: 1061 ms against 2.
- The size of a column of a domain is its domain's: none is drafted, for the type of the field would
  leave the domain's checks and its default behind. Another type does leave them, and the file says it.
- A column the database computes is cast by itself, `USING` being refused there, then its rows are
  computed again: a cast alone keeps 1.3700 where a new row holds 1.3717. Nothing of it is lost, so
  nothing is left to write. It takes two statements (`upstream/postgresql.md`).
- A shorter length, or fewer digits before the point, fails on a value that does not fit, and changes
  nothing. Postgres still cuts the spaces a text ends with past its length, so the file says it.
- Fewer places are a line to write, for they round, and so is a precision given to a `numeric` that had
  none. A release still running has its own writes rounded from then on, which the file says too.
- A default its own column does not hold drafts nothing: no insert would pass, and the entity says both.
- No length is written by a `USING`, which casts, and a cast cuts any text without a word.
- Each way down has the size that stood.
- What a foreign key joins changes size one column after the other, the key in place: Postgres compares
  a `varchar(8)` with a `varchar(16)`.
- A size no field says stays: a word taken off reads as one never written, and dropping a limit is the
  developer's to say. It is listed with the word to write; one that rounds, which the boot refuses, has
  a line of its own.
