//! Covers `src/asked_columns.rs`: what each word of a statement asks of a row, column by column.

use std::sync::Arc;

use nest_rs_authz::Read;
use nest_rs_database::__private::{
    AskedColumns, BelongsTo, Changeset, ColumnName, Condition, Criteria, Decimal, Entity,
    EntityInfo, Expression, HasMany, HasOne, Json, Lengthens, OfCaller, OrderBy, ReadAs, Rows,
    Said, Statement, Subquery, Timestamp, Value,
};
use nest_rs_orm::__private::{Repo, RepoSelect};
use nest_rs_orm_macros::{column_group, condition, entity, expression};
use serde::{Deserialize, Serialize};

#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity]
struct Post {
    id: i64,
    slug: String,
    title: String,
    votes: i64,
    #[column(generated)]
    score: i64,
    home: Place,
    layout: Json<Layout>,
    tags: Vec<String>,
    author_id: i64,
    author: BelongsTo<Author>,
    pinned_by: Option<i64>,
    #[relation(key = pinned_by)]
    pinner: BelongsTo<Author>,
    comments: HasMany<Comment>,
    deleted_at: Option<Timestamp>,
}

#[column_group]
struct Place {
    city: String,
    floor: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Layout {
    theme: String,
}

#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity]
struct Author {
    id: i64,
    name: String,
    banned: bool,
    #[relation(filter = Post::votes.gt(1), order_by = Post::title.asc())]
    best_post: HasOne<Post>,
    #[relation(key = author_id)]
    posts: HasMany<Post>,
}

#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity]
struct Comment {
    id: i64,
    post_id: i64,
    post: BelongsTo<Post>,
    body: String,
}

/// The one vote of an author on a post.
#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity]
struct Vote {
    #[column(key)]
    post_id: i64,
    #[column(key)]
    author_id: i64,
    weight: i64,
}

/// Those `asked` asks of each entity.
fn named(asked: &AskedColumns) -> Vec<String> {
    let of = |(entity, columns): (&'static EntityInfo, &[ColumnName])| {
        let columns = columns.iter();
        let columns = columns.map(|column| format!("{}.{column}", entity.table));
        columns.collect::<Vec<_>>()
    };
    asked.by_entity().flat_map(of).collect()
}

fn of<E: Entity>(ask: impl FnOnce(&mut Criteria)) -> Vec<String> {
    let mut asked = Criteria::new();
    ask(&mut asked);
    named(&AskedColumns::of(E::info(), &asked))
}

fn filter<E: Entity>(condition: Condition<E>) -> Vec<String> {
    of::<E>(|asked| asked.filter(condition))
}

fn with<E: Entity>(member: impl Lengthens<E, E>) -> Vec<String> {
    of::<E>(|asked| drop(member.lengthen(ReadAs::new(E::read), asked)))
}

#[test]
fn a_condition_asks_for_every_column_it_reads() {
    let place = Place {
        city: "Paris".into(),
        floor: Some(1),
    };
    for (condition, asked) in [
        (Post::votes.gt(1), &["post.votes"][..]),
        (Post::votes.gt(Post::id), &["post.votes", "post.id"]),
        (Post::pinned_by.is_null(), &["post.pinned_by"]),
        (
            Post::slug.ignore_case().eq(Post::title),
            &["post.slug", "post.title"],
        ),
        (
            !(Post::slug.eq("a") & (Post::title.eq("b") | Post::slug.eq("c"))),
            &["post.slug", "post.title"],
        ),
        (Post::score.gt(1), &["post.score"]),
        (Post::home.eq(place), &["post.home_city", "post.home_floor"]),
        (Post::home.city.eq("Paris"), &["post.home_city"]),
        (
            (Post::votes + Post::author_id).gt(1),
            &["post.votes", "post.author_id"],
        ),
        (Post::layout.path("theme").eq("dark"), &["post.layout"]),
        (Post::layout.path("theme").gt(1), &["post.layout"]),
        (Post::layout.has_key("theme"), &["post.layout"]),
        (Post::tags.contains("rust"), &["post.tags"]),
        (Post::tags.contains_all(["rust"]), &["post.tags"]),
        (Post::tags.overlaps(["rust"]), &["post.tags"]),
        (Condition::always(), &[]),
    ] {
        assert_eq!(filter(condition), asked);
    }
}

/// Those `condition` asks of a caller's authors, and those it does where the statement is of
/// everyone's.
fn both_ways(condition: Condition<Author>) -> [Vec<String>; 2] {
    let mut asked = Criteria::new();
    asked.filter(condition);
    let everyones = AskedColumns::of_everyones().asking(Author::info(), &asked);
    [
        named(&AskedColumns::of(Author::info(), &asked)),
        named(&everyones),
    ]
}

#[test]
fn a_select_in_a_condition_asks_its_own_caller_for_what_it_reads() {
    let own = || Repo::<Post>::scoped(Read);
    let every = || Repo::<Post>::unscoped().limit(None);
    let voted = |posts: RepoSelect<Post>| posts.filter(Post::votes.gt(1));
    let of_the_groups = || {
        let groups = own().group_by(Post::author_id);
        groups.having(Post::score.max().gt(1))
    };
    let of_a_select = |posts: RepoSelect<Post>| {
        let said = Repo::<Comment>::scoped(Read);
        let said = said.filter(Comment::post_id.is_in(voted(posts).select(Post::id)));
        Author::id.is_in(said.select(Comment::id))
    };
    for (condition, by_a_caller, by_everyone) in [
        (
            Author::name.is_in(voted(own()).select(Post::slug)),
            &["author.name", "post.votes", "post.slug"][..],
            &["post.votes", "post.slug"][..],
        ),
        (
            !Author::id.not_in(own().order_by(Post::title.asc()).select(Post::author_id)),
            &["author.id", "post.title", "post.author_id"],
            &["post.title", "post.author_id"],
        ),
        (
            Author::id.is_in(of_the_groups()),
            &["author.id", "post.score", "post.author_id"],
            &["post.score", "post.author_id"],
        ),
        // Of everyone's rows it asks nothing, but for a caller's select within it.
        (
            Author::name.is_in(voted(every()).select(Post::slug)),
            &["author.name"],
            &[],
        ),
        (
            of_a_select(own()),
            &[
                "author.id",
                "comment.post_id",
                "comment.id",
                "post.votes",
                "post.id",
            ],
            &["comment.post_id", "comment.id", "post.votes", "post.id"],
        ),
        (
            of_a_select(every()),
            &["author.id", "comment.post_id", "comment.id"],
            &["comment.post_id", "comment.id"],
        ),
        (
            Author::posts.has(Post::id.is_in(own().select(Post::votes))),
            &["author.id", "post.author_id", "post.id", "post.votes"],
            &["post.votes"],
        ),
    ] {
        let mut asked = both_ways(condition);
        let mut expected = [by_a_caller, by_everyone].map(|asked| asked.to_vec());
        asked.iter_mut().for_each(|asked| asked.sort());
        expected.iter_mut().for_each(|asked| asked.sort_unstable());
        assert_eq!(asked[0], expected[0]);
        assert_eq!(asked[1], expected[1]);
    }
}

/// An order is asked of the rows a side answers whole: of the values one chose, that side asks it.
#[test]
fn a_union_asks_each_side_for_what_it_reads_and_a_whole_row_for_its_order() {
    type Ask = fn(&mut Criteria);
    let of_posts = |caller: bool, ask: Ask| {
        let mut asked = Criteria::new();
        asked.filter(Post::votes.gt(1));
        ask(&mut asked);
        let caller = caller.then(|| Arc::new(|_, _: &_| None) as Arc<OfCaller>);
        Subquery::new(Post::info(), asked, None, false, caller)
    };
    let whole: Ask = |_| {};
    let slug: Ask = |asked| drop(asked.select::<Post, _>(Post::slug));
    let asks = |side: Subquery, order: OrderBy<Post, Said>| {
        let mut union = Criteria::new();
        union.order_union(&side, order);
        let first = AskedColumns::of_everyones().of_side(&side, &union);
        // Another side is everyone's, whichever comes first.
        let other = of_posts(false, whole);
        let last = AskedColumns::of_everyones().of_side(&other, &union);
        let (first, last) = (named(&first), named(&last.of_side(&side, &union)));
        assert_eq!(first, last);
        first
    };
    let by_title = asks(of_posts(true, whole), Post::title.asc());
    assert_eq!(by_title, ["post.votes", "post.title"]);
    let by_slug = asks(of_posts(true, slug), Post::slug.asc());
    assert_eq!(by_slug, ["post.votes", "post.slug"]);
    assert_eq!(asks(of_posts(false, whole), Post::title.asc()), [""; 0]);
    // The value it goes by is the first side's, whatever another's row has under that name.
    let title: Ask = |asked| drop(asked.select::<Post, _>(Post::title));
    let mut union = Criteria::new();
    union.order_union(&of_posts(false, title), Post::title.asc());
    let other = AskedColumns::of_everyones().of_side(&of_posts(true, slug), &union);
    assert_eq!(named(&other), ["post.votes", "post.slug"]);
    // A select its order asks is of a caller of its own.
    let said = Repo::<Comment>::scoped(Read);
    let said = said.filter(Comment::body.eq("a")).count();
    let by: Expression<Post, String> = expression!("left({Post::slug}, {said})" as String);
    for side in [whole, slug] {
        let by_said = asks(of_posts(false, side), by.clone().asc());
        assert_eq!(by_said, ["comment.body"]);
    }
}

/// Its sides are done with their rows once it puts what they answer in an order.
#[test]
fn a_union_is_ordered_by_no_value_of_a_relation() {
    let refused = |select: bool, order: OrderBy<Post, Said>| {
        let mut side = Criteria::new();
        if select {
            drop(side.select::<Post, _>((Post::id, Post::comments.count())));
        }
        let side = Subquery::new(Post::info(), side, None, false, None);
        let mut union = Criteria::new();
        union.order_union(&side, order);
        let union = Statement::union(vec![(false, side)], union, false);
        let refused = |value: &Value| matches!(value, Value::Refused(..));
        union.values().iter().any(refused)
    };
    let count = || Post::comments.count();
    let slot = count();
    let slot = expression!("{slot} + 1" as i64);
    assert!(refused(false, count().desc()));
    assert!(refused(true, slot.asc()));
    assert!(refused(false, Post::comments.exists().desc()));
    assert!(refused(false, (!count().gt(1)).desc()));
    assert!(!refused(false, (!Post::votes.gt(1)).desc()));
    assert!(refused(true, Post::votes.gt(1).desc()));
    // One a side answers is a column of what it answered.
    assert!(!refused(true, count().desc()));
}

/// A word of a text is a column where a server reads it as one, and where it may.
#[test]
fn a_text_asks_for_the_columns_it_names_by_hand() {
    for (condition, asked) in [
        (condition!("lower({Post::slug}) = 'a'"), &["post.slug"][..]),
        (condition!("lower(slug) = 'a'"), &["post.slug"]),
        (
            condition!("lower(SLUG) = \"title\""),
            &["post.slug", "post.title"],
        ),
        (condition!("post.slug = 'a'"), &["post.slug"]),
        (
            condition!("home_city = 'votes' OR 'it''s a slug, title' = 'b'"),
            &["post.home_city"],
        ),
        (
            condition!("'a' || slug = 'b' AND \"it's\" < title AND 'c' = home_city"),
            &["post.slug", "post.title", "post.home_city"],
        ),
        // Nor is a type one.
        (
            condition!("title::votes = 'a' OR {Post::slug}:: \"title\" = 'b'"),
            &["post.title", "post.slug"],
        ),
        (
            condition!("(slug::votes).title > 1"),
            &["post.slug", "post.title"],
        ),
        (condition!("slug_of(home) > 1 AND slugs = my_slug"), &[]),
        (
            condition!("score + {Post::votes} > 1"),
            &["post.score", "post.votes"],
        ),
    ] {
        assert_eq!(filter::<Post>(condition), asked);
    }
}

/// A name the rows of a select or of a relation have no column by is the row's around them, as the
/// server reads it.
#[test]
fn a_text_asks_the_rows_around_for_what_its_own_have_not() {
    let said = |caller: bool, condition: Condition<Comment>| {
        let comments = match caller {
            true => Repo::<Comment>::scoped(Read).filter(condition),
            false => Repo::<Comment>::unscoped().filter(condition),
        };
        comments.select(Comment::id)
    };
    let by_hand = || condition!("title = 'a' AND body = 'b'");
    for (condition, by_a_caller, by_everyone) in [
        (
            Post::id.is_in(said(true, by_hand())),
            &["comment.body", "comment.id", "post.id", "post.title"][..],
            &["comment.body", "comment.id"][..],
        ),
        // Everyone's rows inside, and still the caller's around.
        (
            Post::id.is_in(said(false, by_hand())),
            &["post.id", "post.title"],
            &[],
        ),
        (
            Post::comments.has(by_hand()),
            &["comment.body", "comment.post_id", "post.id", "post.title"],
            &[],
        ),
        (
            Post::comments.filter(by_hand()).exists(),
            &["comment.body", "comment.post_id", "post.id", "post.title"],
            &[],
        ),
        // The nearest alone, through as many as there are: an author has no title, and a name.
        (
            Post::comments.has(Comment::post.has(Post::author.has(condition!("name = body")))),
            &[
                "author.id",
                "author.name",
                "comment.body",
                "comment.post_id",
                "post.author_id",
                "post.id",
            ],
            &[],
        ),
        (
            Post::author.has(condition!("id = 1")),
            &["author.id", "post.author_id"],
            &[],
        ),
    ] {
        let mut asked = Criteria::new();
        asked.filter(condition);
        let mut by = [
            named(&AskedColumns::of(Post::info(), &asked)),
            named(&AskedColumns::of_everyones().asking(Post::info(), &asked)),
        ];
        by.iter_mut().for_each(|by| by.sort());
        assert_eq!(by[0], by_a_caller);
        assert_eq!(by[1], by_everyone);
    }
    // Of a row joined to its own too, at any depth, and of none read apart.
    fn beside<E: Entity>(member: impl Lengthens<E, E>, by_hand: Condition<E>) -> Vec<String> {
        let mut asked = Criteria::new();
        drop(member.lengthen(ReadAs::new(E::read), &mut asked));
        asked.filter(by_hand);
        let asked = named(&AskedColumns::of(E::info(), &asked)).into_iter();
        let by_hand = |name: &String| ["post.title", "author.name"].contains(&&**name);
        asked.filter(by_hand).collect()
    }
    let both = || condition!("title = name");
    assert_eq!(beside(Comment::post, both()), ["post.title"]);
    // Of each that has it, the row's own too: a lock reads the joined ones apart.
    let mut asked = Criteria::new();
    drop(Post::author.lengthen(ReadAs::new(Post::read), &mut asked));
    asked.filter::<Post>(condition!("id = 1"));
    let asked = named(&AskedColumns::of(Post::info(), &asked));
    assert_eq!(asked, ["author.id", "post.id", "post.author_id"]);
    let authored = beside(Comment::post.with(Post::author), both());
    assert_eq!(authored, ["post.title", "author.name"]);
    let apart = beside(Author::posts, condition!("title = name"));
    assert_eq!(apart, ["author.name"]);
    // And a value told of them, and what a write sets.
    let counted = said(true, condition!("votes > 1"));
    let mut changes = Changeset::default();
    let counted = Repo::<Comment>::scoped(Read)
        .filter(Comment::id.is_in(counted))
        .count();
    changes.set_if_some::<Post, Post, _, _>(
        Post::title,
        Some::<Expression<Post, String>>(expression!("{counted}::text" as String)),
    );
    let asked = AskedColumns::of(Post::info(), &Criteria::new()).and(Post::info(), &changes);
    assert_eq!(named(&asked), ["comment.id", "post.votes"]);
}

#[test]
fn an_order_asks_for_what_it_goes_by() {
    let rank = expression!("rank() OVER (PARTITION BY {Post::author_id} ORDER BY votes)" as i64);
    let asked = of::<Post>(|asked| {
        asked.order_by::<Post, _>(rank.desc());
        asked.order_by(Post::pinned_by.asc().nulls_last());
        asked.order_by(Post::slug.in_order_of(["a", "b"]));
    });
    let order = [
        "post.votes",
        "post.author_id",
        "post.pinned_by",
        "post.slug",
    ];
    assert_eq!(asked, order);
}

#[test]
fn a_select_asks_for_the_values_it_chooses_and_adds_and_for_no_row() {
    let half = || expression!("votes / 2" as i64);
    let chosen = of::<Post>(|asked| drop(asked.select::<Post, _>((Post::slug, half()))));
    assert_eq!(chosen, ["post.slug", "post.votes"]);
    assert_eq!(with::<Post>(half()), ["post.votes"]);
    let within = Author::posts.with(half());
    assert_eq!(
        with::<Author>(within),
        ["author.id", "post.author_id", "post.votes"]
    );
    assert_eq!(of::<Post>(|_| {}), [""; 0]);
}

#[test]
fn what_rows_add_up_to_asks_for_the_columns_it_is_computed_of() {
    let share = expression!("sum({Post::votes}) FILTER (WHERE slug = 'a')" as Option<Decimal>);
    let values = (
        Post::id.count(),
        (Post::author_id + 1).sum(),
        Post::pinned_by.max(),
        share,
    );
    let added = of::<Post>(|asked| drop(asked.select::<Rows<Post>, _>(values)));
    let asked = [
        "post.id",
        "post.author_id",
        "post.pinned_by",
        "post.slug",
        "post.votes",
    ];
    assert_eq!(added, asked);
    assert_eq!(of::<Post>(|asked| *asked = Criteria::counting()), [""; 0]);
}

#[test]
fn a_relation_asks_for_the_columns_it_goes_by_and_for_all_it_is_asked() {
    let banned = || Author::banned.eq(true);
    let by = ["post.author_id", "author.id"];
    assert_eq!(filter(Post::author.exists()), by);
    assert_eq!(with::<Post>(Post::author), by);
    let both = ["post.author_id", "author.id", "author.banned"];
    assert_eq!(filter(Post::author.has(banned())), both);
    assert_eq!(with::<Post>(Post::author.filter(banned())), both);
    // What its declaration asks, then what is asked of the row it chose.
    let best = Author::best_post.has(Post::slug.eq("a"));
    assert_eq!(
        filter(best),
        [
            "author.id",
            "post.author_id",
            "post.votes",
            "post.title",
            "post.slug"
        ]
    );
    // At every depth, and by each of its orders.
    let said = Post::comments.has(Comment::body.eq("a"));
    let posts = Author::posts
        .filter(said)
        .order_by(Post::slug.asc())
        .limit(2);
    let nested = posts.with(Post::pinner.filter(Author::name.eq("a")));
    assert_eq!(
        with::<Author>(nested),
        [
            "author.id",
            "author.name",
            "post.author_id",
            "post.id",
            "post.slug",
            "post.pinned_by",
            "comment.post_id",
            "comment.body",
        ]
    );
    let of_one = of::<Post>(|asked| asked.of(Author::posts.filter(Post::votes.gt(1)), 1));
    assert_eq!(of_one, ["post.votes", "post.author_id", "author.id"]);
    let loaded = named(&AskedColumns::default().through(&Post::author.filter(banned())));
    assert_eq!(loaded, both);
}

#[test]
fn a_group_asks_for_its_keys_and_for_what_it_is_told_by() {
    let groups = |ask: fn(&mut Criteria)| {
        of::<Post>(|asked| {
            drop(asked.group_by::<Post, _>((Post::title, expression!("lower(slug)" as String))));
            ask(asked);
        })
    };
    assert_eq!(groups(|_| {}), ["post.title", "post.slug"]);
    let having = groups(|asked| asked.filter(Post::votes.sum().gt(1)));
    assert_eq!(having, ["post.votes", "post.title", "post.slug"]);
    let order = groups(|asked| asked.order_groups::<Post, _, _>(Post::score.max().asc()));
    assert_eq!(order, ["post.score", "post.title", "post.slug"]);
}

#[test]
fn a_write_asks_for_what_it_computes_from_and_for_nothing_it_sets() {
    let writes = |changes: &Changeset| {
        let none = AskedColumns::of(Post::info(), &Criteria::new());
        named(&none.and(Post::info(), changes))
    };
    let mut plain = Changeset::default();
    plain.set_if_some::<Post, Post, _, _>(Post::title, Some("a"));
    plain.set_if_some::<Post, Post, _, _>(Post::layout.path("theme"), Some("dark"));
    assert_eq!(writes(&plain), [""; 0]);
    let mut given = Changeset::default();
    given.set_if_some::<Post, Post, _, _>(Post::title, Some(Post::title.given()));
    assert_eq!(writes(&given), [""; 0]);
    let mut computed = Changeset::default();
    computed.set_if_some::<Post, Post, _, _>(Post::votes, Some(Post::votes + 1));
    let lower: Expression<Post, String> = expression!("lower(slug)" as String);
    computed.set_if_some::<Post, Post, _, _>(Post::title, Some(lower));
    assert_eq!(writes(&computed), ["post.votes", "post.slug"]);
}

#[test]
fn a_key_is_what_a_row_is_named_by_and_anything_else_is_past_it() {
    fn past<E: Entity>(condition: Condition<E>, entity: &'static EntityInfo) -> bool {
        let mut asked = Criteria::new();
        asked.filter(condition);
        AskedColumns::of(E::info(), &asked).past_key(entity)
    }
    assert!(!past(Condition::<Post>::always(), Post::info()));
    assert!(!past(Post::id.eq(1), Post::info()));
    assert!(past(Post::id.eq(1) & Post::votes.gt(1), Post::info()));
    // Its own key alone, though more is asked of the rows that point to it.
    let commented = || Post::comments.has(Comment::body.eq("a"));
    assert!(!past(commented(), Post::info()));
    assert!(past(commented(), Comment::info()));
    let whole = || Vote::post_id.eq(1) & Vote::author_id.eq(2);
    assert!(!past(whole(), Vote::info()));
    assert!(past(whole() & Vote::weight.gt(1), Vote::info()));
}
