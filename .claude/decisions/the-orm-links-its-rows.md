# The ORM links its rows by an entity of the app's

2026-12-31. `BelongsToMany<Tag, PostTag>` reaches the rows that the rows of another entity link to one,
and takes every word a relation has; `attach`, `detach` and `sync` write the links. Security decided the
shape, then correctness. No app is handed any of it yet.

It stands on `the-orm-loads-its-relations.md`, whose guarantees it keeps, and on
`the-orm-holds-every-row-to-its-caller.md`. The rustdoc of `BelongsToMany`, `Link`, `Repo::attach`,
`detach` and `sync` says how each is written.

**What it guarantees** (`nest-rs-database/src/`: `relation.rs`, `relation_criteria.rs`, `link.rs`;
`nest-rs-orm/src/repo_sync.rs`):

- What is reached is the row a live link its caller may `Read` points to, live and one they may `Read`
  too. Where either is not, the row is not there: no list and no count tells of it, and no refusal but
  that of a link made over it (*Known limits*).
- `with`, `load`, `.of`, `has`, `exists`, `count` and `aggregate` answer what a select of the links,
  each beside the row it points to, answers. A row stands once, since a pair has one link.
- A condition or an order goes by either entity, and each column it asks is asked of its caller, of the
  link's as of the row's. `aggregate` adds up the links, and `.with(PostTag)` answers the link beside the
  row.
- The boot refuses a link whose two columns are not each pointed by a `BelongsTo` its entity declares,
  and one whose pair several rows may hold.
- Both ends of a link made are live rows its writer may read, and the grants asked are those of the
  link's entity: `Create`, `Update` or `Delete`. A link that stands is answered as it stands, its ends
  asked of nobody: it is a row its writer reads.
- A relation is written through where its two columns and those its filter holds to one value each are
  a key or a unique index of the links, and it asks nothing more. The three verbs refuse any other
  alike, before anything is sent.
- `detach` erases the links whose row its caller reads at either end, one deleted by hand among them,
  and counts these alone.
- `sync` is whole or not at all. It holds the row, then the links it finds; erases, then changes, then
  makes, so that a place that must be unique is free for the next link; and names the link a refusal is
  of by its place among those given. A link its caller may not see, or to a row they do not, is neither
  touched nor told, but by that same refusal. A column said as it stands is not written, so no grant is
  asked for it; one its caller may not read is, whatever it holds, or the refusal would tell.

**Decided, and what each refuses:**

- **The link is an entity of the app's, always.** A table no entity names has no tenant, no rule and no
  live row.
- **Its own rule is asked, and none is implied by those of its two ends.** That a visible user is in a
  visible group may be the secret.
- **The links are what is read, the row each points to joined, and needed.** The rows first, their links
  under an `EXISTS`, took longer, and what a link holds is a column of the row read.
- **One word for the columns of either entity**, never `wherePivot`, `orderByPivot` or `withPivot` beside
  the others: rustc tells which entity a column is of.
- **`key = (post_id, tag_id)`**, the column that points here first: `key` is what a relation goes by, one
  column or two.
- **No relation written through in part.** Under `pinned_tags`, whose key is the pair alone, a tag linked
  and not pinned would be met, left as it is, and told as done.
- **`detach` erases a link that a delete stamped too, and `attach` gives none back.** What came back was
  the old link, with the role it held. An `attach` over one is a `UniqueViolation` where the key holds
  deleted links too.
- **No sync without a lock, nor under `repeatable read`.** Two at once would leave the two lists together:
  that level reads the links of before the wait, and a row only locked is no conflict to it. An update of
  the row that changes nothing would be one, and would fire the app's triggers, an `updated_at` among them.
- **No `toggle`**, since a request sent twice undoes itself; and no word for
  `sync(Post::tags, post, Vec::<i64>::new())`, for `attach`, nor for `Repo::<PostTag>::update((post, tag))`.

**Known limits:**

- A condition of both entities under one `|` starts from the links:
  `Repo::<PostTag>::scoped(Read).with(PostTag::tag)`.
- A condition written in SQL says its entity, `let old: Condition<Tag> = condition!("…");`, since either
  may stand there.
- A link that changes is an `UPDATE` of its own: fifty that change are fifty statements in one
  transaction. An `UPDATE … FROM` lists waits for a second caller.
- Two links that swap a unique place are refused by the server at the first of the two, whose constraint
  would have to be `DEFERRABLE`.
- An end is found by its key, of one column.
- A pair held by a link its writer may not read, or by one deleted that its key still counts, is a
  `UniqueViolation` to `attach` and to `sync`: it says that a link is there. The key is the server's, and
  the pair is one its writer named.
- `attach` waits for no sync: a link another session makes while a sync runs may stand beside those it
  was given, and the two may meet in a deadlock, which is worth another run. `detach` takes its links in
  the order of their key, as `sync` does: the two deadlock over a link deleted by hand alone.
- Under `repeatable read`, a unit that makes again a link another session erased since it began, then
  names it among others in one more `attach`, may be answered the erased one: its snapshot shows both, and
  a read of many rows by a unique key stops at the first. Named alone or twice, it is a conflict.
- `sync` compares a text key as Rust does. Under a collation that folds case, which the boot refuses, a
  key given in another case is erased and made again.
- `updated_at` of the row its links change does not move: the app writes a column of its own.
- A link to a row of several entities has no foreign key: one entity of links for each.
- `#[expose(embed)]` alone takes a `BelongsToMany` out, its whole list inside the row, and what a link
  holds goes out by the link's own entity, through a `HasMany`. A connection of the rows it reaches, by
  their key, comes with the change that makes a relation a GraphQL field.

**What it costs.** Postgres 18.7 on the dev container, 200,000 posts, 5,000 tags and 980,000 links, warm
but for the last:

| Read | Time |
|---|---|
| the tags of 1,000 posts, 4,850 links, the tag joined | 12.3 to 13.6 ms |
| the same, a tag looked for by `EXISTS`, then read beside | 13.5 to 18.9 ms |
| the tags of 20 posts | 0.2 ms |
| the first three by name of each of 20 posts | 0.09 ms |
| the last 20 posts of a tag that 2,091 hold, by `.of` | 9.8 ms |
| the posts that hold a tag of one name, 2,091, cold | 78 ms |
