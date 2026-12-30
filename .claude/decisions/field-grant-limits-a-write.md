# A grant's `.fields` limits what a write sets

Settled on 2026-11-05, from the field authorization design the owner asked for ("on ne
veut pas d'angle mort", then "facile, sécurisé sans qu'il se prenne la tête, les
meilleures performances"), its point 9, and proved first: under `.fields([Name])` on
`Update`, an active model setting another column reached the driver.

`.fields` on `Update` and `Create` restricted nothing written. `Repo::update` and
`Creatable` read no field set, while the mask used it to narrow the reply. Now
`Repo::update`, `Updatable::update`, `Creatable::create` and `create_from_active` read
the columns a write chooses before a hook, a pin or a default fills the row, through
`Ability::condition_for_columns`. A column no grant of the action permits answers
`FORBIDDEN` naming it and sends nothing. Otherwise the condition runs in the statement's
`WHERE`, or the create's re-check. A developer who writes no `.fields` on a write sends
the statement he always sent: `Ability::grants_every_column` answers first, so that path
reads no column.

**A grant per column, not one grant for all of them**, by correctness. The design's
sentence was `WHERE pk AND (OR grants whose fields cover them)`, and its branch's test
list says two grants with different columns conjoin; the two differ. The reply's rule is
that a row's columns are the union of the grants it meets, so the write's is that a row
takes a write when, for each column, it meets a grant permitting it:
`(OR grants permitting a) AND (OR grants permitting b) AND NOT (OR denials)`. One grant
for them all would refuse a write the reply's rule permits.

**A replacement carries back what it read**, by the owner's rule on the developer's
everyday code. `#[crud]`'s update is a `PUT` whose input carries every writable field
(`crud-update-is-put.md`), so counting every `Set` column would refuse every `PUT` under
a narrowed grant: `.fields` on `Update` and `#[crud]` could never meet. Kubernetes reads
an immutable field the same way, refusing it only when it changes. So under a narrowed
grant `Updatable::update` compares, and a column left as it stands stays `Unchanged`, out
of the statement, which also leaves what a concurrent writer put there.

**The comparison answers only for what the caller may read**, by security, against the
easier reading: a `PUT` guessing a column it may not read would hear `403` for a wrong
guess and `200` for the right one, which is a read. Such a column counts as written
whatever its value. "May read" is `Ability::can(Read, row)` then `permitted_fields`, so a
relational `Read` grant, which only SQL decides, reads nothing here. A `Read` grant with
no list covers a hidden column too, so `UpdateModel::reads_back` says what a reply shows:
false by default, every column for `#[expose]`'s input, which shows whatever it takes.
The price: a caller who may not read a column a `PUT` carries cannot use that `PUT`.

**What is no write of the caller's:** the key, which addresses the row and which a `Uuid`
input seeds, so `.fields` need not name it (`.when` holds it; a composite key a
hand-written input sets is `.when`'s alone, which the tenant pin already covers); what a
hook, a pin or a default fills, read after; a soft delete's stamp; and a null on a create,
since an input lowers a member it did not carry to one and the two cannot be told apart
there. That null is still sent, as it is for every caller, so a nullable column with a
database default takes `NULL` under an input carrying it, grant or no grant.

**`Manage` limits a write too**: it is every action, and `rules_for` reads its grants
under `Update` and `Create`, so a list on it holds, and an action's own grant with no list
widens it, as on a reply. `Read`'s list says nothing of a write.

**The refusal crosses `DbErr`**, as `DbErr::AccessDenied { permission, resource }`, sea-orm's
own variant for what a role may not do, with `resource` `table(column, column)`: every
caller of `Repo` already reads a `DbErr`, and `?` on `ServiceError` keeps working.
`DbOutcome::Forbidden` reads it. The column list is parsed back only by `error.rs`, which
wrote it.

**Refused:**

- **Dropping a withheld column in silence**, as an allow-list on the input would: the
  caller hears success for a write that did not land (`CLAUDE.md`, *No swallowed error*).
- **Reading the row first and judging in memory**: a round trip per write, a window between
  the two, and a relational rule nothing could decide.
- **A new error type on `Repo::update`**: every service signature and `?` breaks to say what
  a `DbErr` variant already says.
- **`DbErr::Custom` with a sentence**: a class matched by its wording.
- **An escape for a service writing a server-decided column.** It adds the column to the grant
  or moves it to `before_save`. Reopened when a caller needs one.

**The limits named:**

- A write's reply is unchanged: it shows that write's own grant, so `.fields([Title])` on
  `Update` answers `{ "title": … }`, and a GraphQL selection naming what the grant withholds
  refuses the field and rolls the write back. The list is both what the write sets and what
  its reply shows, so a reply narrower than the write cannot be declared, and a write with no
  list answers every exposed column. A reply reading `Read`'s columns is the `Masked<T>` cell's,
  the second pass.
- A row its grants do not permit each column on is `RecordNotUpdated`, a `404`, not told apart
  from a row outside the scope. A column no grant permits at all is what names itself.
- A hand-written service's refusal names the column as the table does, in `detail`: `Repo`
  holds no wire type to read the field's spelling off, where a `#[crud]`'s names the input's
  field. Closing it takes a registry per exposed entity, for a rename alone.
- A tool or a message answering `DbErr` itself answers opaquely, its error filed, as it does
  every `DbErr`; `ServiceError` is what classes one. Nothing fails open.
- `Repo::insert_unscoped` is ability-less by its bar, and reads no grant.

## 2026-11-06 — a write setting nothing holds its scope

Keeping a carried-back column out of the statement can leave a statement with nothing to
set, and sea-orm then sends none and reads the row back by its key alone, the scope sitting
on the `WHERE` it did not send. Proved against Postgres: `Repo::update` handed over a row
outside its scope, a tombstone, and through `Updatable::update` a row outside a narrowed grant.
The hole predates this decision on `Repo::update`; this decision added the path through a
`PUT`. `Repo::update` now reads the row itself in that case, under the same scope, which
keeps "no extra round trip": sea-orm's read was there already, and a write that sends an
`UPDATE` reads nothing.

Refused: sending the no-op anyway (`SET id = id`), which answers correctly but writes a row
version and fires a trigger for a write that changes nothing; and `Repo::update` refusing an
empty write, since a `PUT` changing nothing is a success.

## 2026-11-08 — a write's reply reads what its caller may read

The first limit above moved with the judged row (`mask-provenance.md`, 2026-11-08): a
write's reply is a wire row like any other, judged at `Read` where it is built, so it
shows what the caller may read whatever the write's list. Under `.fields([Id, Title])` on
`Update` and a `Read` grant with no list, a `PUT`'s reply answers every exposed column,
and a mutation selecting one the write's list leaves out answers it, the write landing.

Decided by security, against restoring the cut by the write's list, which the seaorm
e2e's `service.rs` pinned and the first e2e round of the judged row asked back: that cut
answered every exposed column under a write grant naming no list, those `Read`
withholds included, and the row whole to a caller holding no `Read` at all. Judged at
`Read`, a reply never holds what the caller could not read by a `GET`. Restoring the
write's list on the judged row's always-written keys would also take
`#[expose(nullable)]` on every column a write list leaves out, read-side schemas
included, or refuse every narrowed `PUT`, the developer cost the judged row's decision
refused.

**Refused:**

- **The reply cut by the write's list**, as the reply mask did: the openings above.
- **The intersection of the write's list and `Read`'s**: never wider than either, but a
  narrowed write list then withholds non-nullable columns, so the row cannot be built and
  every such `PUT` answers `403` and rolls back.

Held by `nest-rs-authz`'s `judged` suite (a route's and a mutation's reply to a caller
updating every column and reading three) and the seaorm e2e's `service.rs`.

## 2026-11-11 — the refusal crosses `Repo` as `RepoError`

What `Repo` hands out became the framework's `RepoError`
(`repo-hands-out-no-connection.md`, 2026-11-11): a `DbErr` an app holds prints the server's
message and `detail`, the row it refused, through its own `{:?}` or `anyhow` report. The refusal
above now crosses `Repo` as `RepoError::Forbidden { columns }`, naming the columns as the
table does. `DbErr::AccessDenied` stays the shape the write's sea-orm path carries inside
the crate, read back by `From<DbErr> for RepoError`; `DbOutcome` is gone, and a `match` on
`RepoError` is the one way to tell the class. A row its grants do not permit each column on
is `RepoError::NotFound`, and a tool or a message answering a `RepoError` itself answers
opaquely, as before.

The refusal of "a new error type on `Repo::update`" is reversed on the owner's word of
2026-11-11, which agreed the break: `?` into `ServiceError` compiles unchanged, and what
breaks is a signature naming `DbErr` or a `match` on its variants, each mapped in the
upgrading guide's step 11.

## 2026-12-23 — an update keeps its row in its grant

`Repo::update` and `Repo::update_many` judged the row as it was, never the row written: under
`.when(org = mine)` an update handed its row to another org. The statement now answers whether
the row it stored still meets the `Update` rules having a `.when`, in its `RETURNING`, or in a
count by answer for a bulk patch. It is asked whatever columns are set, so what a trigger or a
generated column writes is judged with nothing known of the table. `.from` says what is asked
of the row before alone, the state an update leaves: the same `RETURNING` reads it of
PostgreSQL 18's `old`, a relation's join key included, so a grant whose `.from` the row did not
start in admits nothing it is written into. A denial's `.from` bars by the start alone, its
`.when` before and after. Under `.when` alone, a row found under one grant may be written into
the rows of another: both are the caller's. A refusal tells its caller the columns it set that a
rule reads, never one the table alone moved, which the `warn` names.

A `belongs_to` is asked of the row written by its own key, `EXISTS`, where the `WHERE` asks `IN`:
`IN` in a `RETURNING` read every parent the rule admits for the one row, 15 ms over 200,000,
and `EXISTS` in the `WHERE`, keeping `IN`'s answer for a `NULL` key, loses the semi-join, a
count of 400,000 rows going from 50 to 187 ms. A write's own `WHERE` asks `EXISTS` since
2026-12-30, below.

**A refusal undoes its unit**, by performance and elegance: a savepoint per update is two
round trips on the hot path, paid by every update that is not refused, for a caller who
swallows the refusal, and `atomic` already undoes one statement alone. An update dropped before
it answers does the same, since nobody read its answer. On the pool, where a statement commits
as it answers, the update takes a transaction of its own.

**Refused:**

- **Reading at boot which columns each table derives**, to judge only an update setting one a
  rule reads: a catalog query at every boot, a proof that views, partitions, inheritance and
  rewrite rules each break, a table changed since the boot, and two ways to undo.
- **Judging the active model before the statement**: blind to what the table writes, and to a
  relational rule.
- **Asking nothing of `.from` after the write**: such a grant then admits any row its `.when`
  does, and a row found under another grant leaves the tenant through it.
- **Judging an update by its `.when` before alone, with a lint on the tenant column**: the
  framework cannot name that column, and the opening stays silent.

Held by the seaorm e2e's `repo.rs` and `relational_authz.rs`, and `nest-rs-authz`'s `ability.rs`.

## 2026-12-29 — a write naming another's tenant tells no key held there

Postgres looks a table's unique keys up before a `RETURNING` or a create's re-check judges the
row. Over a key `(org_id, slug)`, a caller of org 1 writing `org_id = 2` heard a unique violation
for a slug org 2 holds and a refusal for a free one, a `409` and a `403` through `#[crud]`: org 2's
slugs, one guess at a time. A write whose values alone put its row out of an equality or a list its
caller's grants hold a column to is now refused before its statement, in the words, with the line
and with the effect on its transaction the refusal had. One policy of several is enough. The
values are the ones about to be sent, so the entity's hook has run; an update so refused no longer
says whether the row it names is there, nor a bulk one whether its condition matched any. A create,
`Repo::update` and `Repo::update_many` are the writes a caller's values reach under a grant: a soft
delete takes the row it read.

**Refused only where the database would refuse it too**, by correctness: a value is another where
its column tells the two apart, whatever an integer's width. An enum of the database's own compares
its labels exactly. A text is read by its collation: a nondeterministic one ignores case, accents or
punctuation, and a numeric one a number's leading zeros; at their first strength Lithuanian's and
Frisian's read `y` as `i`, traditional Swedish's and Finnish's `w` as `v`. Two texts are told apart
by what is left. A primary key is a value of a create alone: an update addresses its row by it, and
answers as it did. The check a statement carries stays, and judges everything else.

**What stays told**, a write meeting the key first:

- A key holding no column a grant pins, `UNIQUE (email)` over every tenant: its violation says the
  value is taken, whoever holds it. The way out is the app's, the tenant in the key.
- A value nobody sent: a column left unset, one the database computes, one a trigger writes, and a
  null on a create, which an input writes for a member it did not carry and a trigger may fill.
- Two values Rust does not compare as the column does: a date or a time, which a column may round,
  a decimal, a float, a document, an array, a network address, a single `char`, a column written
  through `save_as`, two texts alike but for case, punctuation, leading zeros, `y` for `i`
  or `w` for `v`, and a text beyond ASCII. Integers, booleans, UUIDs, a database enum, bytes
  and any other two texts are told apart.
- A grant asking anything else: a comparison, a null test, `not`, a relation, a `.from`, or a
  denial. A table whose tenant is its parent's, `p.related(…)`, is one: `UNIQUE (parent_id, slug)`
  tells a slug held under another tenant's parent.
- `Repo::insert_unscoped`, its on-conflict form and `Repo::upsert_unscoped`, which read no grant.

**The writes refused where they landed**, a value sent out of scope and brought back into it by the
database: by a `BEFORE` trigger; by a collation given `rules` of its own that hold two ASCII texts
equal; and by a nondeterministic Hungarian one, which reads a doubled digraph as its short form,
`mecscs` as `meccs`, `aszsz` as `assz`, `anynyi` as `annyi`. Nothing in the entity says so, and a
`before_save` hook does what the trigger does and is read.

**Refused:** asking the database first whether the row would pass, a round trip per write and a
window beside it; answering every violation as a refusal, which would hide a caller's own taken
slug from them; and reading the key's columns off the catalog to answer the ones a grant pins, which
tells no better than the values and says nothing for a foreign key, whose row a write names alike.

## 2026-12-30 — a write that waited asks a relation's rule of the row as it is

At `READ COMMITTED`, a write that waited for a row asks its condition again of the version the
other transaction left, but beside the rows the first version was *joined* to. A subquery the
planner turned into a semi-join or an anti-join is thus answered for the parent the row had. Seen
on two connections, the row moved to another parent while the write waited:

| The rule, through a relation | PostgreSQL 18.7 | PostgreSQL 19.0 |
|---|---|---|
| a denial, `NOT key IN (…)`, a `belongs_to` | held | the row is written |
| a denial, `NOT EXISTS (…)`, a `has_many` from another column than the key | the row is written | the row is written |
| a grant, `IN` or `EXISTS`, both parents admitted | the row is left out | the row is left out |

19 plans the first as an anti-join where the column holds no `NULL`. An update undid what a denial's
`.when` bars, by the check of its `RETURNING`. A delete and a soft delete had none, and an update or
an `update_many` none either for a denial's `.from`, decided where the update started: that one
was written.

**Every write of a stored row asks its rules by the one lowering a `RETURNING` had**, by security:
a relation is `EXISTS (…) IS TRUE`, correlated to the row's own key. `EXISTS` is never null, so
`IS TRUE` changes no answer, and the planner makes a join of none under it. `Repo::delete`,
`soft_delete`, `update`, `update_many` and a create's re-check read it from `write_scope` alone. A
query keeps the join, which reads many rows and waits for none. An on-conflict insert finds a row
under no rule.

What the caller of `update_many` asks of another table in a subquery of its own is no rule, and was
answered as wrongly: a filter by `NOT EXISTS` wrote the row moved out of it, one by `IN` left out the
row still in it. Each part of that filter holding a subquery stands in an `IS TRUE` too, the others
left to their index.

**It costs a write by key nothing**, by performance. A rule on plain columns is written as it was.
Of a page by its key among 200,000, under a rule through 10,000 folders, a median in microseconds:

| | 18.7 before | after | 19.0 before | after |
|---|---|---|---|---|
| delete, a `belongs_to` granting | 51 | 49 | 39 | 25 |
| delete, a `belongs_to` denying | 236 | 27 | 46 | 38 |
| delete, a `has_many` denying | 28 | 18 | 29 | 19 |

An `update_many` over the 200,000 pays more where it had a join, and the subquery is still hashed:
134 ms before and 204 after under a grant that admits 4,000, 2,542 and 3,573 under a denial that
leaves nearly all, 2,138 and 2,212 under a `has_many` denial.

**What stays**: the related table is read as it was when the statement began, so a parent barred
while the write waits does not hold it. Only a lock on the parent does.

**Refused:** `(<scope>) IS TRUE` over the whole condition. It closes as much, but it hides a plain
column from the planner, so an index led by the tenant, or its partition, no longer serves,
and a `belongs_to` kept as `IN` reads every parent the rule admits, 260 microseconds here in place
of 50. `OFFSET 0` in the subquery, which does not hold an `IN`. And reading the row under a lock
before writing it, a round trip per write.
