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
  changed, and a deployed environment is refused before anything is dialled.
- What differs is what the boot says differs, `differences`, and a new variant of `Differing` does not
  compile until the draft answers it. After the last statement it answers what the draft said it left,
  and nothing else: a second draft of the same entities writes nothing.
- No file is written while a question stands, an answer is refused, two entities disagree, the server
  is lost or a signal came. The command dates the files after the last listed, lists them and writes
  them at once, or none.
- A column gone beside one missing of its type is a question, and so are a table, a type and a label;
  a field that took the name of one that went; and a required column nothing fills any more. Each is
  printed at once, with the flags that answer it.
- What destroys is written where `--drop` names it, and nowhere else. What no entity says and no
  answer drops stays, and is listed with what it still does. What no entity has the words for, a GIN
  index, a check, a trigger, a view, is never mentioned.
- What holds another leaves before it, in whatever order the drops are named: a key before the index
  and the columns it stands on, a column before its type. Where nothing says that it leaves, the
  refusal names it.
- A constant said for a column is the default of its table. One said for a group stays Rust's: a group
  is one value, and a default on each of its columns would fill a part of one.
- A default an insert writes a null over is dropped, unless another entity of the table leaves the
  column to it. It holds no value of anyone's, and its way down puts it back.
- Every statement of a file ran on the scratch database after those before it, and so did its way
  down, then its way up again. A way down Postgres refuses becomes a line to write that says so.
- A change of type is written where every value is kept or the statement fails whole. Any other is a
  line to write, with its reason. A column a sequence of its own fills takes the sequence along: the
  sequence of a `serial` stops at 2,147,483,647 whatever its column became.
- Nobody waits for what reads a whole table. An index of a table that stood is built `CONCURRENTLY`,
  alone in its file, before the one it replaces leaves. A foreign key and a `NOT NULL` are added
  `NOT VALID`, which holds every new row, and validated in the next file, which reads the table under a
  lock its readers and writers do not meet. A table the draft creates says them inline.
- A required column with no constant takes four files: added, filled, required, validated. The one to
  fill is a line for the developer, and says that `#[column(default = …)]` does it in one file where
  one value is right for every row.
- A name or a label never leaves its line in a comment or a sentence, no function an entity names as a
  default is called, and nothing left on the search path is called by a statement of the draft's own
  (CVE-2018-1058).

**How it is held.** `tests/e2e/draft/` names each case. Beside it, two schemas are drawn at random, the
second by one to eight edits of the first; each is drafted, answered at random, applied, undone and
applied again, and `pg_dump` compares the result with a new database made whole. It found what no case
named, each of them what stood in the way of a drop. No column group is drawn.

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
- **Comparing a default, a length or a precision in the draft alone.** Each joins `TableShape` first,
  so the boot reads it too.

**Known limits:**

- The app has to compile first, and a line still to write has to be written before the next draft.
- The migrations listed are not squashed, and a list of SeaORM's is not taken over.
- A change of type rewrites the table under a lock: on a large one, add a column, fill it by a job
  and drop the old one, over two releases.
- A changed primary key, and a key whose type changes with the keys pointing at it, are lines to write.
- The order of an enum's labels, a changed default, a length and a precision are not compared.
- A field that took the name of another of the same type is not seen: the column is the same to
  Postgres. The old name is listed as kept, and `--drop post.note --rename post.note_ref=note` says it.
- A `--keep` is asked again at each draft until the column leaves.
- Rows that break a change are met by `up`, not by the draft: the file says which.
- A `NOT NULL` and an identity's sequence keep their first name after a rename, and an emptied schema
  stays.
- An entity declared in an app's crate is seen once `draft.rs` names that crate too.
- The role needs `CREATEDB`, and a URL of production exported in a developer's shell makes the scratch
  database there: it makes and drops only `nestrs_scratch_…`.
- Not run: PgBouncer, a managed server, a `draft` binary linked on macOS.
