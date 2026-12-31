# The ORM holds every row to its caller

2026-12-25. `Repo` is how the framework's own ORM reads and writes a row, and nothing else of it
does. It reaches the rows its caller's rules let through and leaves rows they let stand, held by
the statement itself. Security decided what follows, then correctness. No app is handed any of it
yet.

It stands on `the-orm-types-its-entities.md` (conditions, reads), `the-orm-types-its-writes.md`
(what a write says) and `the-orm-opens-its-own-pool.md` (the unit of work). The rustdoc of `Repo`,
of its builders and of `RowRules` says how each is written.

## Which rows are reached

**What it guarantees** (`nest-rs-orm/src/repo_scope.rs`, `nest-rs-authz/src/row_rule.rs`,
`nest-rs-database/src/table.rs`):

- A statement reaches the live rows that a grant of its caller's admits for its action and that
  no denial bars. `scoped(Delete)`, `with_tombstones`, `delete` and `delete_many` reach the deleted
  ones too, and `restore` them alone.
- No function that finds rows does so without a `RowFilter`, which the compiler asks for. Three
  statements take none and go on from keys a filtered one answered: `dangling`,
  `restore_pointing` and `held_back`.
- Whose rows they are is read off the unit running when the statement is sent. No argument says
  it, so none is wrong or forgotten.
- With no unit it is an error. A job with no ability is refused each verb that does not say
  `unscoped()`. Anyone else with no ability, or whom no grant opens the entity to, reaches no row,
  and nothing is sent: a line says why, once for an entity and an action.
- `Repo::<Post>::unscoped()`, in front of any verb, is the one way out of the rules. It lifts
  nothing else: the unit still, and the live rows still.
- A relation asked for in a condition reaches the live rows its caller may read, under a `!` as
  without one: `!Post::author.has(..)` finds the posts of a deleted author, or of one they may not
  read, among the posts they reach. One a rule writes reaches the rows whosever they are: it is the
  policy's word, and a policy needing a second grant to mean what it says would open and close by
  accident.
- A rule's relation finds live rows alone where finding one opens, and deleted ones too where
  finding one bars: in a `cannot`, or under a `!`, two of which undo each other, through every
  relation nested in it, whether `has` asks it or `.of(..)` in a select. Read alike in both, a denial was
  lifted by a soft delete of the row it names, which the one it bars may be allowed to do.
- A select inside a statement reads the rows its own word says, `scoped`, `with_tombstones` or
  `unscoped()`, in the unit of the statement around, whose word says nothing for it, nor its own for that
  one. The same holds of each side of a union.
- A rule asks a select of everyone's rows alone, for the reason a relation of its is of everyone's: one
  of a caller's is refused, at any depth. Where it bars, it reads the deleted rows too.
- A rule asks no select that has a bound, groups or an aggregate, and no relation with an order or a bound,
  by `has` or by `.of(..)`, whichever way it stands. `strikes.count().lt(1)` and the latest post being a draft open where few are
  found, or where one is not: deleting a row would open what it closes. What is left, `is_in` of a plain
  select, `has` and `exists`, opens fewer rows once one is deleted. So a rule asks a relation by the
  last two alone: never by a value of it, null or one less once a row is deleted, nor by a condition
  answered as a value, `false` then.
- A row out of reach fails nothing its caller asks. The server asks the conditions of a `WHERE` in
  the order it likes, so `views + n > 0` failed on a row of another tenant and told of it. What a
  row can fail is asked behind a `CASE` holding the grant, in a filter, in a relation's condition
  and in an order; what cannot is a closed list, `Node::can_fail`, whose `match` a new kind of
  condition must enter. A virtual column can, since PostgreSQL 18 computes it as it reads it, and one
  its table stores cannot: the entity says which, `#[column(generated = virtual)]` or
  `#[column(generated)]`, and the boot holds it to the table. So can what a relation adds up of integers,
  which is cast to an `i64`. What a group computes is fenced in its
  place, and so is what a select inside a statement answers (`the-orm-selects-values.md`).
- A deleted row fails nothing either, whoever asks, an unscoped statement as one whose grant asks
  nothing: a filter's `CASE` holds that the row is live. An index of the live rows on what the filter
  computes, read a page at a time, failed on a deleted one (`.claude/upstream/postgresql.md`). An
  order alone needs none: a row is put in it once it is found live. An entity with no soft delete,
  read by who reads it all, has no `CASE`.
- How many calls say a rule changes nothing of what it grants, nor of what it fills.

## What a statement asks is read

A `fields` grant said what a reply shows and let a filter ask the rest: `.filter(User::salary.gt(n))`
told the salary by halving, an order by it told who earns more, and an update copied it into a column
one reads.

**What it guarantees** (`nest-rs-database/src/`: `criteria.rs`, `asked_columns.rs`;
`nest-rs-authz/src/row_rule.rs`; `nest-rs-orm/src/repo_scope.rs`):

- A scoped statement that asks for a column some `Read` grant of its caller's leaves out answers
  `RepoError::Forbidden`, which names each of them, and nothing is sent. One grant is enough,
  whichever policy says it, since which grant opens a row is known row by row, and the statement is
  one. A key is never left out.
- Asked for are the columns of a filter, an order, a chosen or computed value, a group's key, an
  aggregate and a `having`; those a relation adds, at every depth, and the two it goes by; those a
  write computes a value from; and the key an upsert meets a row by.
- A column that a text of `condition!` or `expression!` names by hand is asked for as one in its
  slots, and of the row the server reads it off: the nearest around that has one of that name, and each
  joined to it, which a lock reads apart. Inside a select or a relation, `has(condition!("slug = 'a'"))`
  reads the outer row where the inner has no `slug`. A word between single quotes names none, nor a
  type after `::`.
- What a statement names beside a row starts with `nestrs_`, which no column does and no text may name: a
  column an app called `v` was read as the value of a select around it, and a delete took three rows
  for one.
- Not asked for are the columns of a row answered whole, which are the edge's to mask, a policy's own
  conditions, `.given()`, and a document of which a write sets a place.
- A write that asks for a column of its row past the key reaches only the rows its caller may `Read`
  too, as PostgreSQL's own row security does: the number of rows it changed would tell of the others.
  Asking for none, it is sent as it was, and so it is where both actions are granted alike.
- A select inside a statement asks what it asks alone, of its own caller: at every depth, in a value set,
  in a relation and in a union, whose order is asked of each side that answers its rows whole. It is so
  in a statement of `unscoped()`, since which of everyone's rows come back would tell the column. For the
  rest `unscoped()` asks nothing of anyone.

**Refused:**

- **A null in place of the column, or the rows narrowed to those whose grant gives it.** A total, a
  page or an order that passes rows over in silence is wrong, and a refusal names what to write in the
  policy.
- **An exception for `votes = votes + 1`.** PostgreSQL's own rights ask `SELECT` for it, for a `WHERE`
  and for the target of a conflict, and nothing for `votes = 3`.

## What a write leaves

**What it guarantees** (`repo_insert.rs`, `repo_update.rs`, `repo_update_many.rs`):

- A write finds its rows under its action's grant, and the same statement judges each row it
  leaves, on the values the database keeps: a default, a rounding and a trigger run before it are
  judged too, where what was sent did not already put the row out. An unknown is a no. One row of an
  `update_many` left outside refuses them all.
- A rule's `from` is asked of the row found alone, read by `RETURNING old`: a row another session
  moved meanwhile is judged as it stood when it was locked. A denial saying `from` and `when`
  bars an update where the first holds of the row found and the second of the row found or left.
- An insert fills its row in this order, the later winning: its dates, what the entity fills, what
  its caller's `Create` grants hold to one value, what the insert says. A grant fills only a
  column marked `granted` or `tenant`; what it asks of any other is judged and never written.
- A marked column that neither the insert nor a grant decides is refused by its name before
  anything is sent, and an unscoped insert says each of them itself.
- Each column set needs a grant that reaches the row and permits it. One that none permits is
  refused by its name, unsent. A null given by `.set` is a column set; a `None` in `NewPost` is one
  left unsaid: a null in a new row, and nothing said of a row met. A default is the database's to
  give only where the entity says so, `#[column(default)]`, which takes the column out of `NewPost`.
- What an insert leaves unsaid, an `.or_update` leaves as it stands in the row it meets, and asks no
  grant for. Its `.given()` is a null, whatever fills a new row there, but in a column that holds
  none.
- A group is one value: an insert saying one member says them all, those it leaves out being null,
  whatever the entity would have filled it with. In a group marked `granted` they stay a grant's to
  decide, and one that none decides is refused by its name, as any marked column is. No default of
  its table's speaks for a group, so its entity writes it whole,
  `#[column(default = Address { … })]`, and a bare `default` there does not compile. A grant on it
  names it whole, `Shop::home`: one leaving a member of a required group out refuses every insert.
  The restrictive reading, security decides.
- A value that alone puts the row out of its caller's scope is refused unsent
  (`RowFilter::excludes`): the database looks its unique keys up before it judges the row, and the
  violation would tell of a key held there. One policy putting it out is enough. It reads what the
  caller sent alone, so a value under an equality or a list is sent as the column will hold it:
  `ADA` is refused where the rule says `ada`, though a trigger would lower it. Security decides.
- A column of the key marked `granted` or `tenant` is set by a caller's insert as any other one
  marked so, and judged; the rest of the key is an unscoped insert's to say.
- `.or_existing` answers the live row met where its caller reads it, `.or_update` changes it
  where they may update it. Met out of reach, or deleted, which the index of a
  key may hold too, both answer the unique violation of a plain insert.
- `NotFound` says the same words of a row that is gone and of one out of reach. The operator alone
  is told of the second, by its id where that is a `Uuid` or a number.
- A refusal names to its caller the columns they set, and to the operator every column the rules
  read, never a value.
- A write that answers anything but its result or `NotFound` leaves its unit able only to roll
  back, sent or not. A caller going on past a refusal says so with `atomic`. One refused for want
  of its unit's turn undoes nothing, since it never ran.
- A write is one statement. More are sent where an insert meets a row, to read it or to say what
  keeps it out; where a key finds no row, for the operator's line; and by a soft delete and a
  restore, which go on as the next section says.

## What a key points at

A relation is the declaration, and nothing else is written: a key a write gives points to a live row
its caller may read, or nothing is written.

**What it guarantees** (`nest-rs-database/src/reference.rs`, `Reference::all`):

- The row is asked for inside the statement that writes, first among its conditions, and by the
  column the relation points to. So a key out of reach is answered before a unique key is looked up,
  and the same way whether that key is free or held. A read sent before would be raced.
- Whoever writes the key, it is held: a second entity of the table that declares no relation gives
  it under the first one's, by a field of its own or by a member of a group. A `ColumnName` is equal
  to another that names the same column, however either is made.
- An insert asks in the `HAVING` of `INSERT … SELECT`, and with nothing to ask stays a `VALUES`. A
  `WHERE` would not do: `SELECT count(*), $1 WHERE false` answers a row, so an aggregate in an
  `expression!` went past it.
- Each of the caller's policies is asked in turn whether it lets them read the row, never the merged
  `Read` of all. One is excused where its own rules hold the key to that very value, by an equality:
  a caller inserts under their own id with no right to read themselves. Merged, the equality of one
  policy would lift what another withholds.
- Missing, deleted and out of reach are one answer, `UnknownReference`, naming each key at fault and
  no value. The operator alone is told, at `warn`, of a live row out of reach, by the entity it is
  of, and that no rule reads that entity where none does.
- A write is sent once. Where it wrote nothing, one read says why: a key at fault, else an update
  that no row met. Where the row is there and every key stands, its parent came back meanwhile, and
  the write is lost to a conflict, to run again. Sent a second time, it did what its triggers do
  twice, for a race. Three other causes answer as that race does, no row in each, and every time:
  a `BEFORE` trigger that answers `NULL`, row security that lets the row be read and not updated,
  and an `expression!` of an insert that answers none. Nothing tells them apart, so the attempts are
  bounded by whoever runs them.
- An update by its key gives a row back the key it holds, wherever that one points by now: nothing
  new is pointed at, and PostgreSQL asks nothing of a foreign key that did not change. A form that
  sends every field would else be refused because an author left. It takes one condition of the row,
  read again where the row changed meanwhile, and its parent is neither read nor locked where an
  index finds the row. An `update_many` asks for the key all the same: of the rows it finds some may
  hold it and others not, and those would be passed over in silence.
- A default of the app's, a key every policy holds, and any value given under `unscoped()`, are asked
  for a live row alone, and only where the entity pointed to keeps its deleted rows: the foreign key
  says the rest. Unscoped, one at fault is a `ForeignKeyViolation`, and one the statement computes is
  not asked for. A row inserted already deleted asks nothing, nor does a row given its own key, by an
  upsert too where that key is what meets the row.
- The row pointed to is locked `FOR KEY SHARE` where it can be soft-deleted, which an ordinary
  update of it does not wait for, and a soft delete takes its rows `FOR UPDATE`, whether or not an
  entity of its binary points to them: another binary's may. A write meeting a soft delete under way
  waits for it and is then refused; one that came first holds the delete back until its transaction
  ends, and the delete then takes its row too.
- A key the statement computes is refused unsent for a caller: its value is known once the row is
  written, past the unique keys. `.given()` is read as what the insert gives.
- `.or_existing` answers a row its caller reads as it stands, its keys unasked. `.or_update` asks for
  those of the insert and those of the row it would meet, whichever happens.

A key costs one index lookup, run once a statement, and no round trip. Measured on 18.6, prepared, an
insert takes 23 µs with one key asked for and 21 with none, 39 with three against 30, and an update of
a key 33 against 29: what the same SQL written by hand takes, within 4 %.

## What a delete takes with it

A relation's `on_delete` is one word, and it means the same whether the row it points to is erased
or keeps a `deleted_at`. `restrict` stands where none is written.

| Word | The row is erased | The row is stamped |
|---|---|---|
| `restrict` | the foreign key refuses while a row points to it, live or deleted | refused while a live row, not deleted with it, points to it |
| `cascade` | the pointing rows are erased, live or deleted | the live pointing rows are stamped, then those pointing to them |
| `set_null` | the pointing keys are emptied | the same, in live and deleted rows, for good |

**What it guarantees** (`nest-rs-orm/src/repo_deletion.rs`):

- The rows asked for are under their caller's `Delete` grant. Those that follow are asked no right:
  the relation says what becomes of them, as PostgreSQL's own referential actions bypass row
  security. The declaration on the key is the visible line.
- Everything a soft delete stamps bears one instant. A restore gives back the rows asked for, and
  each row deleted since that same instant as the one it points to: what was deleted before stays
  so.
- What points to a row is followed by the column each relation points to, never by the key of the
  entity the delete was asked of: two entities may read one table by different keys, and the key of
  one names another tenant's row by the other. A restore checks the relations of every entity of the
  table too, whichever it was asked of.
- `restrict` is asked once, when every cascade has ended: a row deleted with the one it points to
  holds nothing, whatever the depth it was reached at.
- A row is locked before it is stamped where others may point to it, so the delete waits for one
  being inserted and takes it too.
- No restore leaves a live row pointing to a deleted one, among those it gives back. One given
  back on the way is held back, and comes back with what holds it; one asked for refuses the whole.
  So a post comes back although one of its commenters has left since, without that comment.
- Two entities of one table saying different words for one key refuse the boot
  (`the-boot-holds-entities-to-the-schema.md`), and a `cascade` that would erase what points to a
  row kept does not compile.

**An erase stays the server's**, and it answers otherwise where a cascade and a `restrict` both
reach a row: a report that goes with its author, holds a post by `restrict`, and that post goes with
the author too. A `DELETE` checks the key as its own cascades run. It passes where the report is
reached no later than the post, and is refused where more cascades lead to the report (`23001`,
and `23503` under `NO ACTION`). A soft delete passes in both. Only a key `DEFERRABLE INITIALLY
DEFERRED` would make the two agree, a migration of every table: `RESTRICT` is kept, the stricter
of the two standing where rows are gone for good.

A `DELETE` is refused too (`23503`) where a row that goes with another has two `set_null` keys
emptied on the way: the server asks a row's other keys again at the second, the one it goes by
included, whose row is gone. A plain `DELETE` of the same rows meets the same.

## The operators, functions and types are the server's

PostgreSQL takes the operator nearest to its operands' types, wherever it stands on the app's
search path (CVE-2018-1058). For a column that is a `varchar`, of a domain, an enum or an array, a
role that may create in one of its schemas could so run its own function as the app, by the
tenant's filter itself. Each operator is written `OPERATOR(pg_catalog.=)` and each function
`pg_catalog.lower(`; what takes no schema, `LIKE`, `IN (SELECT`, `IS DISTINCT FROM` and `nullif`,
is written by what it stands for. The plans and the times are the same.

A type is written the same way, `$1::pg_catalog.text`, by the name the catalog gives it. On a path
that puts `pg_catalog` after another schema, a domain named `text` left there is the one `::text`
finds, and its check is a function: it ran at every value bound, whoever's the rows. What SQL spells
by keywords of its own, `bigint` or `double precision`, no path hides, and is written like the
others, `int8`, `float8`: one rule, and no list of which spelling is safe. An app's enum keeps the
name its entity gives, as its table does. A run of migrations names each table, function, operator
and type of the server's so too. Measured on 18.6, a select of five casts takes 16 µs parsed each
time and 5 µs prepared, by either spelling.

Refused in its place: `SET search_path` for the statement, which would hold the app's triggers to
it; a cast, which closes nothing on the side of the column; the schema only where a type asks for
it, the boot reading a domain by its base; and a `warn` at boot alone, which leaves the filter open
until someone reads it and does not see a right given later.

## Refused

- **PostgreSQL 17.** It reads the row as it was only through a locking CTE: 7.9 ms against 2.4 for
  900 rows, for a server the current stack does not take either.
- **The row as it was by a join or a subquery.** It is the snapshot's: a rule leaving only drafts
  passed a post another session had just published.
- **`IN` for a relation.** Five times the cost of one row under two grants, and a null key that a
  denial then bars.
- **A savepoint, then a read back.** Two or three round trips, and the values of the read in place
  of the write's.
- **Parent and children stamped by one statement.** Its snapshot misses a child inserted beside it.
- **Each row a cascade reaches under its caller's own right.** It would tell them which rows exist,
  and a post half deleted is no answer.
- **A caller given to `Repo` as an argument.** The unit has it.
- **An `_unscoped` twin for each verb.** Ten names for one word.

## Known limits

Of what a caller learns:

- A unique key held by a row out of reach is told by its violation. The way out is the app's, the
  tenant in the key, `unique(org_id, slug)`, for a write is refused unsent where a value it gives
  puts the row out of an equality or a list its grants ask. What puts it out otherwise meets the
  key first: a value the database computes or a trigger writes, one `.or_update` brings from its
  insert, one its column rounds, a date or a document, and a grant asking anything else, a denial
  or a relation among them.
- `Repo` answers whole rows, the columns its caller's `Read` grant withholds among them: a service is
  handed them, and the edge masks them.
- A policy's own `condition!`, or a generated column it reads, that fails on a row fails every
  statement it holds, whoever's the row is.

Of what is judged:

- An `AFTER` trigger's change, or a rule's of the table, is not seen by the write that caused it.
- A rule through a relation reads the related row as it stood when the statement began, and
  `update_many` under one to its own table judges each row against the others as they were.
  Closing it takes `SERIALIZABLE`, or a lock on the related row at each write.
- A denial through a relation does not bar a row whose key is null: it points to nothing.

- A key is asked as the write gives it: one a trigger, a default of the table or a generated column
  sets is not asked. Closing it takes a statement that reads what it wrote.
- A row is excused for pointing to itself by the key its insert gives. Where a `BEFORE INSERT`
  trigger names it otherwise, it points to whichever row bears that key, one out of its caller's
  reach among them.
- What becomes of the row pointed to once it was asked for, but its soft delete, is not held: it may
  go to another tenant. Closing it takes a lock that every update of a parent waits for.
- An erase racing the write answers the server's `ForeignKeyViolation`. A parent that comes after its
  child is refused, one inserted under a deferred foreign key or by a trigger of the child's own: the
  parent goes first.
- The lock and the walk of a soft delete hold under READ COMMITTED, the default. Under a database's
  own `repeatable read`, the delete reads the snapshot its unit began with, and leaves live a row put
  there since.
- A write that gives several keys, or that waits on a unique key, may meet a delete of one of their
  parents in a deadlock. It is a `SerializationFailure`, to run again: a delete goes from the parent
  down, and no order of the keys follows it.
- A key says nothing of its row's tenant: a caller of two, and a job, may point from the one to the
  other. A rule that asks it says so, `Post::author.has(Author::org_id.eq(id))`.
- An update that gives back the key its row holds is not refused where another value is, so it tells
  a caller who may write a column and not read it that they guessed right. An `.or_update` asks for
  every key it gives: the row it meets is not known yet.
- The lock takes `UPDATE` on one column of the entity pointed to, where it keeps its deleted rows. The
  boot says a right withheld.

Of a delete:

- A table pointing here that no linked entity says is not walked, nor is one whose entity names
  this table otherwise, `public.post` for `post`: its rows stay live on a deleted parent. An entity
  whose module is not imported is walked, and not compared at boot.
- Two deletes within one microsecond share their instant, and undoing one gives back what the
  other took. A column naming the delete would close it, a migration for every app.
- A delete sends a statement for each relation to a row it reached, depth after depth, and a
  restore one for each cascade, then its checks. Under a generic plan a restore of 20,000 rows of a
  composite key takes 430 ms, against 29.
- Two walks over the same rows may deadlock, which is worth another run. A row held back meets its
  unique keys first, and may be refused for one.

Of the rest:

- What an app writes itself, a text of `condition!` or `expression!` and its triggers, still calls
  what its path finds. So is a table or an enum its entity names with no schema: `table =
  "app.post"` says which.
- What is asked behind the `CASE` no longer finds its rows by an index of its own: the tenant's
  serves it, and where nobody's grant narrows it, none does. Of 500,000 rows, 50 found by such an
  index took 0.3 milliseconds and take 50; a scan costs the same with the `CASE` as without. It is of
  a condition written in SQL: a column the table computes and stores, `#[column(generated)]`, says the
  same and keeps its index.
- That `CASE` says the caller's grant again, so a grant through a relation asks for its row twice.
- Not run: PostgreSQL behind a real PgBouncer, on a managed server, or in plaintext. MariaDB is
  designed and not built: it answers no row to an update, so its engine reads the rows locked,
  writes them, then reads them judged, in one transaction.

## What holds it

The compiler holds the filter. `nest-rs-orm/tests/e2e/repo_scope.rs` holds what it says: a table of
the paths to a row for the reads, one for the writes and one for the deletes, each run under two
tenants with each filter taken away in turn, which must change an answer. Review holds that a new
path joins one. `search_path.rs` leaves a trap nearer than each operator, function and type a
statement names, and `migrations/record.rs` than those of a run. `repo_deletion.rs` runs what a
delete takes and gives back.

Beside the suites, two random testers were run on PostgreSQL 18.6: one held 1.7 million calls of
`Repo`, on schemas drawn at random, to a model of it; the other held units of work to what the
database kept, their statements dropped and their connections cut or killed. Neither found a
difference left.

## 2026-12-29 — a row meets each of its caller's policies

An ability narrowed by another holds both rule sets, never their product
(`repo-hands-out-no-connection.md`, 2026-12-29), and the ORM asks every one of them
(`nest-rs-authz/src/row_rule.rs`), of the rows a relation reaches too:

- A statement reaches a row that each set admits, a write leaves one that each lets stand, and an
  entity one of them opens nothing of has no row to reach.
- Each column set needs, in each set, a grant that reaches the row and permits it. What any of
  them withholds is refused by its name, in the order the call set it.
- A grant of any of them fills a fresh row. Two holding a column to two values leave it undecided,
  and so does one asking anything else of it, a null test included, as `Creatable` has it.

Refused: writing the product of the grants. It grows with each policy, and no bound of it leaves
the rules what they say.

## 2026-12-30 — the rows of one call are held as each alone is

`insert_many`, its `.or_existing` and its `.or_update` are three more paths to a row, and
`repo_scope.rs` runs each under two tenants as it does the others. A row of the call is judged by the
rules its own columns call for, never by its neighbour's, and a key it gives is asked for as one alone
is. `Forbidden` and `UnknownReference` say the `row` they are of. The line filed for the operator does
not: a filter reads one constant message.

A third random tester held calls of 0 to 60 rows, whose columns differ, to the loop of `insert` on a copy
of the database: the same rows but for the keys the database gives, the same refusal of the same row.
