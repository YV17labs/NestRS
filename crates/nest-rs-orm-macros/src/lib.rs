//! The macros of NestRS's own ORM.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use std::path::Path;

use proc_macro::TokenStream;

mod column_enum;
mod column_group;
mod column_size;
mod column_type;
mod entity;
mod exposure;
mod factory;
mod index;
mod inverse;
mod literal;
mod migrations;
mod relation;
mod seeder;

/// Declares a table by the struct its rows are read into: each field is a column, and
/// its type says what the column holds, an `Option` where it may be null. One whose type is a
/// [`macro@column_group`] is several.
///
/// A column is read strictly: a `String` holds a `text` or a `varchar`. No field reads a
/// `citext` or a `char(n)`, whose values the database finds equal where Rust does not:
/// make the column a `text`, and compare with `.ignore_case()`.
///
/// Keys:
///
/// - `table = "billing.invoice"` — the table, after its schema and a dot where it has
///   one; the struct's name in snake case when unsaid.
/// - `unique(org_id, slug)`, `index(org_id, votes)` — two columns or more, in this order,
///   that no two live rows hold alike, or that rows are found fast by. Each may be
///   written again; a column alone says it itself.
///
/// Three fields say by their name when their row was written: `created_at: Timestamp`, by its
/// insert; `updated_at: Timestamp`, by each write that sets something; and
/// `deleted_at: Option<Timestamp>`, since when it is deleted, a row that stays and no select
/// reads. The names are reserved: a column that says something else takes another field name,
/// and `#[column(name = "updated_at")]`.
///
/// Beside `Post` stands `NewPost`, what an insert takes: every column but the key `id`, the
/// three dates and those marked `default`, `granted`, `tenant` or `generated`. A field left `None`
/// is a null, whatever the table's default. The insert's `.set` reaches each one left out, but a
/// generated one. `NewPost::from(post)` copies a row, and
/// `NewPost { title, ..post.into() }` all of it but a column: what is left out is filled anew.
///
/// An entity belongs to the innermost module whose folder holds it. An app that imports this
/// module does not start on a table that is not what the entity says, and is told what differs,
/// field by field.
///
/// On a field, `#[column(…)]` takes:
///
/// - `name = "ref"` — the column's name; the field's when unsaid.
/// - `key` — the field is the key, or one of the two to four that make it, in the
///   struct's order, and the insert gives it. When no field says it, the key is the field
///   `id`, which nobody gives: a `Uuid` is minted, a v7, as its row is inserted, and an `i16`,
///   an `i32` or an `i64` is the database's, by an identity column. None is an `Option` nor a
///   `Secret`: a row is found by its key, which closes every order.
/// - `default`, `default = PostStatus::Draft` — an insert may leave the column out: the
///   table's own default fills it, or the value does, computed at each insert. A constant is
///   also the default a drafted migration writes. A group takes a value alone,
///   `default = Address { … }`, which none is drafted for.
/// - `granted` — an insert leaves the column out: what its caller is granted fills it, where
///   their grants hold it to one value, and `.set` says it where they do not.
/// - `tenant` — the row belongs to the tenant this column names, which an insert leaves out as
///   one `granted`: a rule written on that tenant reaches its rows alone. A row has one.
/// - `generated` — the database computes the column: it is read, never written, so it is
///   none a delete writes (`deleted_at`, the key of a relation saying `set_null`). Its table
///   stores it, unless `generated = virtual`, which computes it as it is read: that may fail, on a
///   row the statement would leave out too, so what asks of it finds no row by an index, and it is
///   neither `unique`, `index` nor the key of anything.
/// - `unique`, `index` — no two live rows hold the same value, or rows are found fast by it.
/// - `length = 200` — the column is a `varchar(200)`, where the field is kept as a text: a
///   `String`, a `Secret<String>`, a `#[column_type(String)]`, an enum kept as one. It counts
///   characters, from 1 to 10485760, the spaces a text ends with among them. A constant says it too.
/// - `precision = 10, scale = 2` — the column is a `numeric(10,2)`, where the field is kept as a
///   `Decimal`: ten digits at most, two of them past the point. One is never said without the other.
///
/// A value past its column's size is refused before anything is sent, never cut nor rounded, and a
/// number fits where its column keeps it as it is, `1.500` in two places as `1.50`: one computed is
/// rounded by the app, `price.round(2)`. What the database computes is its own to round or to refuse.
///
/// No field carries a `#[cfg]`: a table has the same columns in every build.
///
/// A field whose type is written `BelongsTo<User>`, never an `Option` of it, is no column of
/// the row: it says that a column points to a row of `User`, and that column is indexed
/// without being asked. Its key says that it may point to no row, by being an `Option`. Its
/// `#[relation(…)]` takes:
///
/// - `key = author_id` — the column, of the type of the one it points to, or an `Option` of
///   it; the field's name and `_id` when unsaid.
/// - `to = code` — the column of `User` it points to, which is `unique`; its key when unsaid.
/// - `on_delete = cascade` — deleting the row pointed to deletes this one; `set_null`
///   empties the key instead, and `restrict`, when unsaid, refuses to delete it.
///
/// `HasMany<Comment>` is the other way: the rows of `Comment` that point to this one, by the
/// relation to it that `Comment` declares; `HasOne<Comment>` is one of them, the first in the
/// order said, or the only one where their key is `unique`. Its `#[relation(…)]` takes:
///
/// - `key = post_id` — their column that points here, where `Comment` holds more than one, or
///   the entity points to itself.
/// - `to = code` — the column of this entity it points to; its key when unsaid.
/// - `filter = Comment::hidden.eq(false)` — those of them it is of.
/// - `order_by = Comment::created_at.desc()` — the order they are read in.
///
/// `BelongsToMany<Tag, PostTag>` reaches the rows of `Tag` that the rows of `PostTag` link to this
/// one, by the `BelongsTo` that `PostTag` declares to either. Its `#[relation(…)]` takes `filter` and
/// `order_by`, of a column of either entity, and:
///
/// - `key = (post_id, tag_id)` — the two columns of `PostTag`, the one that points here first; each
///   entity's name and `_id` when unsaid.
///
/// # What goes out
///
/// `Post` crosses no wire, a body, a schema and a queue among them: a field marked
/// `#[expose]` goes out, and no other, in `ExposedPost`, which `.expose()` makes of a row read.
/// On a field, `#[expose]` takes nothing, or:
///
/// - `nullable` — a grant may withhold the column, which is then `null`. An `Option` says it
///   by itself; a grant that leaves any other column out, the key aside, is refused when its
///   ability is built.
/// - `embed` — on a relation, which goes out no other way: its row goes out inside, `null` where
///   there is none its reader may read, or its list. Two that would add the same to a row are
///   refused, and two entities that embed each other do not compile. In a row read by `unscoped()`
///   nobody judges the link of a `BelongsToMany`, the row linked alone: read the links beside,
///   `.with(Post::tags.with(PostTag))`, and answer a DTO of what each may show.
/// - `complexity = 5` — what GraphQL counts for the field, `1` when unsaid.
///
/// On the struct:
///
/// - `graphql` — `ExposedPost` is a GraphQL object too, named `Post` as in every schema. It
///   needs the feature `graphql`.
/// - `complex` — an app adds fields to that object, by a `#[ComplexObject]` on `ExposedPost`. They
///   answer where the row does.
///
/// A column goes out as its type does:
///
/// | Type | JSON | GraphQL |
/// |---|---|---|
/// | `Uuid` | its text | `ID` |
/// | `Timestamp` | RFC 3339, ending in `Z` | `DateTime` |
/// | `Date`, `Time`, `LocalDateTime`, `Decimal` | its text | the scalar of that name |
/// | `IpAddr` | its text | `IP` |
/// | a number, a `bool`, a `String` | itself | itself |
/// | a [`macro@column_type`] | what it is stored as | the same |
/// | a [`macro@column_enum`] | what its `#[wire_enum]` says | what its `#[wire_enum(graphql)]` says |
/// | a [`macro@column_group`], a `Json<T>` | what the app's own type derives | the same |
///
/// An `Option` and a `Vec` go out as what they hold. A `Secret`, a `Vec<u8>` and a
/// `Json<serde_json::Value>` go out nowhere.
///
/// # What it gets
///
/// The entity gets `Clone` and `Debug`, as `NewPost` does, and one constant per column and per
/// relation, under the field's name and visibility: a method of the entity cannot take a
/// column's name. A condition asks something of the rows a relation finds,
/// `Post::author.has(User::banned.eq(false))`, or whether there is any,
/// `Post::comments.exists()`. `Post` is a value too, which a rule on its rows names. Any other
/// derive stands under `#[entity]`: above it, it would read the relations, which are taken off.
#[proc_macro_attribute]
pub fn entity(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(entity::entity(args.into(), input.into())).into()
}

/// Stores a type of the app's in a column of another type: `#[column_type(String)] pub
/// struct Email(String);`, a tuple struct of one field.
///
/// The field is what the column holds, or a type that converts into it by `From`. It then
/// goes wherever that type does: a field of an entity, a value to compare, an item
/// of a `Vec`, a key and the key of a relation, each operator of a text or an array
/// included.
///
/// One place says what is valid, the app's `TryFrom<String>`, or a `From<String>` where
/// every one is. It is asked each time a value is read, from a row or from a body, and
/// without it the type does not compile. A value it refuses is said to be no `Email`, and
/// its own error, which may quote the value, is never repeated.
///
/// `#[column_type(Uuid)]` needs none, so an id of its own type is one line:
/// `#[column_type(Uuid)] pub struct PostId(Uuid);`. The macro writes its `From<Uuid>`, and
/// a rule of the app's cannot stand beside it. The field may be another crate's type which
/// a `Uuid` converts into and from, a ULID's. `Uuid` is read by its spelling: under an
/// alias, the compiler asks for the `TryFrom`.
///
/// The type gets `Clone`, and `Debug`, `Serialize` and `Deserialize` as the type it is stored
/// as: one stored as a `Secret<String>` is printed and said as `<redacted>`. It has the
/// `JsonSchema` of that type too, which a `Secret` has none of: a field of a body holding one
/// takes `#[schemars(with = "String")]`.
#[proc_macro_attribute]
pub fn column_type(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(column_type::column_type(args.into(), input.into())).into()
}

/// Stores an enum of unit variants by its labels, in a `text`; `#[column_enum(type =
/// "billing.post_status")]` stores it in a type of the database's own, after its schema and a
/// dot where it has one.
///
/// A variant's label is its name in snake case, `InReview` being `in_review`, or the one
/// `#[column(name = "in-review")]` gives. A row holding another is refused when it is read,
/// and a column of another type than `type` names as the select is parsed, by its field's
/// name.
///
/// No `<` compares it and no `asc()` orders it: the database orders its own type as that
/// type lists it and a text by its letters, neither being the order the enum is written in.
/// The order is said where it is asked, `Post::status.in_order_of([Status::Open,
/// Status::Closed])`.
///
/// The enum gets `Clone`, `Copy`, `Debug`, `PartialEq` and `Eq`. One said in a body too takes
/// `#[wire_enum]`, above this one or under it.
#[proc_macro_attribute]
pub fn column_enum(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(column_enum::column_enum(args.into(), input.into())).into()
}

/// Keeps one value over several columns: `#[column_group] pub struct Address { pub street:
/// String, pub city: String }`, a struct with named fields.
///
/// An entity holds it as a field, `shipping: Address`, whose columns are `shipping_street` and
/// `shipping_city`: the field's name, or its `#[column(name = "…")]`, then the member's.
/// `Customer::shipping.city` is a column like any other, and
/// `Customer::shipping.eq(&address)` is true or false of every row, an absent member being
/// asked for as null. There is no `ne`: `!` before it keeps every other row.
///
/// Under an `Option` every column may be null, and `None` is read where all are: a row
/// holding some and missing a member that is no `Option` is refused by that member's name.
///
/// An update sets it whole or by a member, `Customer::shipping.city`; a member that is no
/// `Option` takes no `None`, the group under an `Option` does. An insert saying a member says the
/// group whole, the others being null, or what a grant holds them to where the group is marked
/// `granted`, one that none decides being refused by its name: grant it whole too,
/// `Customer::shipping`, since a grant leaving out a member of one that is no `Option` refuses
/// every insert.
///
/// A member says its size as a field of [`macro@entity`] does, `#[column(length = 2)] pub country:
/// String`, and nothing else.
///
/// A group is no key, stands in no index, is not generated, and holds no group nor document. One that
/// is exposed goes out whole: a member added to it goes out at once.
///
/// It gets `Clone` and `Debug`, and `AddressColumns` beside it, what stands under the
/// field's name on the entity.
#[proc_macro_attribute]
pub fn column_group(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(column_group::column_group(args.into(), input.into())).into()
}

/// Writes a condition in SQL, where no comparison of a column says it.
///
/// It takes one literal, which stands between parentheses of its own. Between braces a
/// slot holds a column or an expression of the entity the select reads, or a value, owned
/// or borrowed, which is bound and never written:
/// `condition!("similarity({Post::title}, {typed}) > 0.3")`. A `Vec` or a slice of
/// what `is_in` takes is one array: `{Post::id} = ANY({ids})`. A column holding a `Secret`
/// is taken too, and what the text then tells of it is its author's to answer for. A column
/// always goes in a slot: its bare name reads as another table's once one is joined.
///
/// A text that would read a table (`SELECT`, `TABLE`, `VALUES`, `WITH`, a function known
/// to run a query it is given as a text), close a parenthesis it did not open, or hold a
/// comment, a second statement, a placeholder or a backslash is a compile error. A
/// function of the app's own that reads a table is not known here.
///
/// Its operators and its functions are looked for on the app's search path, where another role may
/// have left a nearer one (CVE-2018-1058). What a comparison of a column writes is the server's.
#[proc_macro]
pub fn condition(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(literal::condition(input.into())).into()
}

/// Writes a value the database computes for each row in SQL, with the type it answers,
/// one a column holds: `expression!("length({Post::title})" as i32)`. It stands where a column does,
/// in a filter and in an order, in a `select`, as what `with` adds to a row, and in a group, as a key
/// of it or as what it adds up to.
///
/// Its text is held to what `condition!` holds one to. A function that answers several rows,
/// such as `generate_series`, has no place in it: each row read would be answered once per
/// row of the function's.
#[proc_macro]
pub fn expression(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(literal::expression(input.into())).into()
}

/// `migrations!["20260101_000000_create_post", …]` — the list of an app's
/// migrations, each read from the crate's `sql/<name>.sql` and compiled into the
/// binary: nothing is read nor parsed when it runs. `nest_rs_orm::__private::migrate` runs
/// it, and shows a whole binary.
///
/// A file is SQL cut by a line of its own, which says how it is undone:
///
/// ```sql
/// CREATE TABLE post (id bigint PRIMARY KEY, title text NOT NULL);
///
/// -- down
/// DROP TABLE post;
/// ```
///
/// - `-- down`: what stands below undoes what stands above. Nothing below means there is
///   nothing to undo.
/// - `-- cannot be undone: <why>`, in its place: `down` refuses it, and says why.
/// - `-- outside a transaction`, as the first line: neither part runs in a transaction, as
///   `CREATE INDEX CONCURRENTLY` asks, and each is one statement at most.
/// - `-- replaces <name>`, above the first statement: the file stands for that migration, which
///   leaves the list. It says why it cannot be undone.
///
/// # Expands to
///
/// A constant `&'static [Migration]`. A name of anything but ASCII letters, digits, `_`
/// and `-`, a file that is no migration, one that is not there and a list out of the order
/// of its dates are compile errors, each at the name it is about, all of a list's at once.
#[proc_macro]
pub fn migrations(input: TokenStream) -> TokenStream {
    #[expect(
        clippy::disallowed_methods,
        reason = "cargo's own variable, naming the crate being compiled"
    )]
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let variable = ::nest_rs_codegen::__private::unfinished_variable();
    #[expect(
        clippy::disallowed_methods,
        reason = "what `nestrs` sets on the cargo it runs, for this crate to compile by"
    )]
    let lists_unfinished = std::env::var_os(&variable).is_some();
    ::nest_rs_codegen::reroot(migrations::migrations(
        input.into(),
        &Path::new(&folder).join("sql"),
        &variable,
        lists_unfinished,
    ))
    .into()
}

/// Marks a provider that writes rows: `#[seeder] pub struct PostsSeeder;`, whose
/// `impl Seeder for PostsSeeder` says which.
///
/// It takes what it needs by `#[inject]`, as an `#[injectable]` does, and runs where a module that
/// the `seed` binary's own reaches lists it, in the order of that list: a word on the command
/// line calls it by its name in snake case, less `Seeder`, `posts` here.
/// `nest_rs_orm::__private::seed` runs it, and shows a whole binary.
#[proc_macro_attribute]
pub fn seeder(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(seeder::seeder(args.into(), input.into())).into()
}

/// Declares a factory, which makes rows for a test and for a seeder: `#[factory(Post, author =
/// UserFactory)] pub struct PostFactory;`, whose `definition` says what a row is.
///
/// ```ignore
/// #[factory(Post, author = UserFactory)]
/// pub struct PostFactory;
///
/// impl PostFactory {
///     fn definition(fake: &mut Fake) -> NewPost {
///         NewPost { title: fake.sentence(), body: fake.paragraph() }
///     }
///
///     pub fn published(self) -> Self {
///         self.set(Post::status, PostStatus::Published)
///     }
/// }
///
/// // A key the `New…` asks for is read off its parent: each stands after `fake`, in their order.
/// #[factory(Comment, post = PostFactory, by = UserFactory)]
/// pub struct CommentFactory;
///
/// impl CommentFactory {
///     fn definition(fake: &mut Fake, post: &Post, by: &User) -> NewComment {
///         NewComment { post_id: post.id, by_id: by.id, body: fake.sentence() }
///     }
/// }
///
/// let post = PostFactory::new().published().insert().await?;
/// let hers = PostFactory::new().set(Post::author, &ada).insert_many(3).await?;
/// let posts = PostFactory::new()
///     .set(Post::author, UserFactory::new().named("Ada"))
///     .each(|post, n| post.set(Post::title, format!("Post {n}")))
///     .insert_many(20)
///     .await?;
/// let comments = CommentFactory::new().among(&users).insert_many(100).await?;
/// ```
///
/// | Word | What it does |
/// |---|---|
/// | `.set(Post::title, …)` | This column, in every row. |
/// | `.set(Post::author, &ada)`, or a factory | This parent, for every row. |
/// | `.each(\|post, n\| …)` | What one row alone says, `n` its place from 0: `post` takes `.set` and `.set_if_some`. |
/// | `.among(&users)` | Every `User` the rows and their parents need is one of these, in turn: two lists meet in every pair. |
/// | `.insert()`, `.insert_many(n)` | Makes them, a million at most, and answers the row, or the rows in their order. |
///
/// A row is what `definition` answers, then each `.set`, then each `.each`, whichever was written
/// first. They are inserted as `Repo::<Post>::unscoped().insert_many(…)` does it: one refused is told
/// by its place, and none is kept, nor any parent made for them. So it writes past every rule of who
/// may, in a caller's unit too; and a workspace built whole, `cargo build --workspace`, turns the feature
/// `seed` on for the binary that serves.
///
/// # Its parents
///
/// The attribute names those a row cannot be without, six at most. Each is, in this order: what `.set`
/// says, by the relation or by its key, one for every row; one of `.among`, in turn; one its factory
/// makes, for each row its own. A row that says nothing of a parent's key is given it. A relation the
/// attribute leaves out is a state's to say, `self.set(Post::editor, UserFactory::new())`, and the row
/// that a key said of it by hand points to is looked up. Rows of `.among` that none points to are
/// refused, and so is a parent named whose key `.set` says is `None`.
///
/// The rows of a call and all their parents are of one tenant: the one said by `.set` on its column, by
/// a row, a factory or an `.among` given, else that of the first parent. Whatever is of another is
/// refused, and so is a row whose tenant nothing says. Two tenants are compared where both are the same
/// entity's. A row given whose entity says no tenant is taken as it stands.
///
/// # The same rows
///
/// The same test makes the same rows. What one holds comes from the path of the test, its table, which
/// call of the test on that table makes it, and its place: raising a count adds rows and moves none, a
/// call added before another gives new rows to that one. A key that is one `Uuid`, and that nothing
/// says, comes from the same four, a v7 in the order of the rows, whatever the definition says.
///
/// The rows are told by the thread that runs the test: in a task it spawned, or in two calls at once,
/// say a unique column by hand.
///
/// # In a seeder
///
/// The name of the seeder stands for the path of the test, and ends each `email`, `user_name` and
/// `slug` made up: a seeder renamed writes its rows again. Run again, it leaves a row there as it is: one
/// is found by its key where each row of the call says it whole, else by the first `unique` that each
/// says with no null. A call that says neither is refused, since each run would add its rows again.
///
/// A row deleted since fails the seeder. So does one that is not what its call is told: of another
/// tenant, of another parent or unique column than `.set` or `.each` says, of a parent that is none of
/// `.among`, or already the row of another call. The list of `.among` may grow, and a row there keeps
/// its parent; read it in a fixed order, `.order_by(User::id.asc())`.
#[proc_macro_attribute]
pub fn factory(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(factory::factory(args.into(), input.into())).into()
}
