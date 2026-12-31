//! Covers `nest-rs-database`'s `src/relation.rs`: a value asked of the rows a relation reaches is what a
//! select of them answers, wherever it stands and whoever asks.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::pin::Pin;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_database::__private::{
    ColumnType, Condition, Entity, Expression, Nulls, OrderBy, Said, Selectable,
};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{condition, expression};

use crate::BLOG;
use crate::blog::{
    Author, Comment, Failed, For, NewPost, Post, PostStatus, ability, forbidden, unit,
};
use crate::lab::Lab;
use crate::repo_aggregate::{PLANS, set};

/// Two replies to each comment, a quarter of them deleted, and who pinned some of the comments.
const REPLIES: &str = "\
    UPDATE comment SET pinned_by =
        CASE WHEN id % 3 = 0 THEN 1 WHEN id % 50 = 0 THEN 2 WHEN id % 7 = 0 THEN 5 END;
    INSERT INTO comment (id, org_id, post_id, reply_to, body, deleted_at)
        SELECT 5000 + n * 10000 + id, org_id, post_id, id, 'reply',
               CASE WHEN (id + n) % 4 = 0 THEN now() END
        FROM comment, generate_series(0, 1) AS n";

/// One of a tenant, one held by what relations of the rows ask, one who reads some of the rows alone, and
/// everyone.
const CALLERS: [fn() -> For; 4] = [
    || {
        For::Caller(ability(|rules| {
            rules.tenant(1).can(Read, (Author, Post, Comment));
        }))
    },
    || {
        For::Caller(ability(|rules| {
            rules.can(Read, Author).when(Author::org_id.eq(1));
            let unbanned = Post::author.has(Author::banned.eq(false));
            rules.can(Read, Post).when(unbanned);
            let ours = Comment::post.has(Post::author.has(Author::org_id.eq(1)));
            rules.can(Read, Comment).when(ours);
        }))
    },
    || {
        For::Caller(ability(|rules| {
            rules.can(Read, Post);
            rules.can(Read, Author).when(Author::id.ne(1));
            rules.can(Read, Comment).when(Comment::id.lt(5000));
            rules.can(Read, Comment).when(Comment::pinned_by.eq(1));
        }))
    },
    || For::Job,
];

/// The word a select says whose rows it reads by.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Word {
    Scoped,
    Tombstones,
    Unscoped,
}

/// Those `caller` may say.
fn words(caller: &For) -> &'static [Word] {
    match caller {
        For::Caller(_) => &[Word::Scoped, Word::Tombstones, Word::Unscoped],
        _ => &[Word::Unscoped],
    }
}

fn posts(word: Word) -> RepoSelect<Post> {
    match word {
        Word::Scoped => Repo::scoped(Read),
        Word::Tombstones => Repo::with_tombstones(Read),
        Word::Unscoped => Repo::unscoped().limit(None),
    }
}

/// The rows a relation reaches there, which are live.
fn reached<E: Entity>(word: Word) -> RepoSelect<E> {
    match word {
        Word::Unscoped => Repo::unscoped().limit(None),
        _ => Repo::scoped(Read),
    }
}

fn on(word: Word, post: &Post) -> RepoSelect<Comment> {
    reached(word).filter(Comment::post_id.eq(post.id))
}

fn replies(word: Word, comment: &Comment) -> RepoSelect<Comment> {
    reached(word).filter(Comment::reply_to.eq(comment.id))
}

async fn author(word: Word, post: &Post) -> Result<Option<Author>, RepoError> {
    match post.author_id {
        Some(id) => reached(word).find_by_id(id).await,
        None => Ok(None),
    }
}

/// A number, or none.
trait Number: ColumnType<Scalar = i64> {
    fn known(self) -> Option<i64>;

    /// The greatest first and none last.
    fn greatest(value: Expression<Post, Self>) -> OrderBy<Post, Said>;
}

impl Number for i64 {
    fn known(self) -> Option<i64> {
        Some(self)
    }

    fn greatest(value: Expression<Post, Self>) -> OrderBy<Post, Said> {
        value.desc()
    }
}

impl Number for Option<i64> {
    fn known(self) -> Option<i64> {
        self
    }

    fn greatest(value: Expression<Post, Self>) -> OrderBy<Post, Said> {
        value.desc().nulls_last()
    }
}

/// What a select of the rows a relation reaches answers for one post.
type Model = fn(Word, Post) -> Pin<Box<dyn Future<Output = Result<Option<i64>, RepoError>> + Send>>;

fn known<T: Number>(rows: Vec<(i64, T)>) -> Vec<(i64, Option<i64>)> {
    let known = |(id, value): (i64, T)| (id, value.known());
    rows.into_iter().map(known).collect()
}

/// `value` of each post, wherever one stands, is what `model` answers.
async fn holds<T: Number>(
    word: Word,
    said: &str,
    value: Expression<Post, T>,
    model: Model,
) -> Result<(), RepoError>
where
    Expression<Post, T>: Selectable<Post, Value = T>,
    <T::OfNoRow as Nulls>::Of<i64>: Number,
{
    let said = format!("{said}, {word:?}");
    let by_id = || posts(word).order_by(Post::id.asc());
    let mut told = Vec::new();
    for post in by_id().all().await? {
        told.push((post.id, model(word, post).await?));
    }
    let chosen = by_id().select((Post::id, value.clone())).all().await?;
    assert_eq!(known(chosen), told, "chosen: {said}");
    for above in [0, 1, 2, 4, 1200] {
        let kept = by_id().filter(value.clone().gt(above));
        let kept = kept.select(Post::id).all().await?;
        let model = told.iter().filter(|(_, held)| *held > Some(above));
        let model: Vec<i64> = model.map(|(id, _)| *id).collect();
        assert_eq!(kept, model, "past {above}: {said}");
    }
    let mut greatest = told.clone();
    greatest.sort_by_key(|(id, held)| Reverse((*held, *id)));
    for bound in [None, Some(3)] {
        let rows = posts(word).order_by(T::greatest(value.clone()));
        let rows = rows.with(value.clone()).limit(bound).all().await?;
        let rows = rows.into_iter().map(|(post, value)| (post.id, value));
        let model = &greatest[..bound.map_or(greatest.len(), |_| greatest.len().min(3))];
        assert_eq!(known(rows.collect()), model, "in order: {said}");
    }
    let mut sizes: BTreeMap<Option<i64>, i64> = BTreeMap::new();
    for (_, held) in &told {
        *sizes.entry(*held).or_default() += 1;
    }
    // Asked for with the key, a tuple of a number of any kind is no row `with` lengthens here.
    let size = posts(word)
        .group_by(value.clone())
        .order_by(Post::id.count().desc());
    let mut keys: Vec<Option<i64>> = Vec::new();
    for key in size.all().await? {
        keys.push(key.known());
    }
    keys.sort_unstable();
    assert_eq!(
        keys,
        sizes.keys().copied().collect::<Vec<_>>(),
        "groups: {said}"
    );
    let slot = value.clone();
    let twice = expression!("{slot} + {slot}" as Option<i64>);
    let twice = by_id().select(twice).all().await?;
    let model: Vec<_> = told.iter().map(|(_, held)| Some((*held)? * 2)).collect();
    assert_eq!(twice, model, "in a slot: {said}");
    let slot = value.clone();
    let sum = posts(word).aggregate(expression!("sum({slot})::bigint" as Option<i64>));
    let held: Vec<i64> = told.iter().filter_map(|(_, held)| *held).collect();
    let model = (!held.is_empty()).then(|| held.iter().sum());
    assert_eq!(sum.await?, model, "added up: {said}");
    // Beside the posts of an author, and of the one a comment is on.
    let of_authors = reached::<Author>(word).with(Author::posts.with(value.clone()));
    let of_authors = of_authors.all().await?;
    let of_authors = of_authors.into_iter().flat_map(|(_, posts)| posts);
    let of_comments = reached::<Comment>(word).with(Comment::post.with(value));
    let of_comments = of_comments.all().await?;
    let of_comments = of_comments.into_iter().filter_map(|(_, post)| post);
    for (post, value) in of_authors.chain(of_comments) {
        let model = told.iter().find(|(id, _)| *id == post.id);
        assert_eq!(Some(&(post.id, value.known())), model, "beside one: {said}");
    }
    Ok(())
}

fn many(count: u64) -> i64 {
    i64::try_from(count).expect("a few")
}

async fn every_value(word: Word) -> Result<(), RepoError> {
    let pinned = || Comment::pinned_by.is_not_null();
    let page = || {
        Post::comments
            .order_by(Comment::id.desc())
            .limit(2)
            .offset(1)
    };
    fn page_on(word: Word, post: &Post) -> RepoSelect<Comment> {
        let last = on(word, post).order_by(Comment::id.desc());
        last.limit(2).offset(1)
    }
    holds(word, "how many", Post::comments.count(), |word, post| {
        Box::pin(async move { Ok(Some(many(on(word, &post).count().await?))) })
    })
    .await?;
    let some = Post::comments.filter(pinned()).count();
    holds(word, "how many of some", some, |word, post| {
        Box::pin(async move {
            let pinned = on(word, &post).filter(Comment::pinned_by.is_not_null());
            Ok(Some(many(pinned.count().await?)))
        })
    })
    .await?;
    holds(word, "how many of a page", page().count(), |word, post| {
        Box::pin(async move { Ok(Some(many(page_on(word, &post).count().await?))) })
    })
    .await?;
    let sum = page().aggregate(Comment::id.sum());
    holds(word, "the sum of a page", sum, |word, post| {
        Box::pin(async move { page_on(word, &post).aggregate(Comment::id.sum()).await })
    })
    .await?;
    let greatest = Post::comments.aggregate(Comment::pinned_by.max());
    holds(word, "the greatest", greatest, |word, post| {
        Box::pin(async move { on(word, &post).aggregate(Comment::pinned_by.max()).await })
    })
    .await?;
    let distinct = Post::comments.aggregate(Comment::pinned_by.count_distinct());
    holds(word, "how many apart", distinct, |word, post| {
        Box::pin(async move {
            let distinct = on(word, &post).aggregate(Comment::pinned_by.count_distinct());
            distinct.await.map(Some)
        })
    })
    .await?;
    let one = Post::author.select(Author::id);
    holds(word, "of the one", one, |word, post| {
        Box::pin(async move { Ok(author(word, &post).await?.map(|author| author.id)) })
    })
    .await?;
    let some = Post::author.filter(Author::banned.eq(false));
    holds(
        word,
        "of the one, of some",
        some.select(Author::id),
        |word, post| {
            Box::pin(async move {
                let author = author(word, &post).await?.filter(|author| !author.banned);
                Ok(author.map(|author| author.id))
            })
        },
    )
    .await?;
    let latest = Post::author.select(Author::latest_post.select(Post::id));
    holds(word, "of the first of the one", latest, |word, post| {
        Box::pin(async move {
            let Some(author) = author(word, &post).await? else {
                return Ok(None);
            };
            let latest = reached::<Post>(word).filter(Post::author_id.eq(author.id));
            latest.aggregate(Post::id.max()).await
        })
    })
    .await?;
    let siblings = Post::author.select(Author::posts.count());
    holds(word, "how many of the one", siblings, |word, post| {
        Box::pin(async move {
            let Some(author) = author(word, &post).await? else {
                return Ok(None);
            };
            let siblings = reached::<Post>(word).filter(Post::author_id.eq(author.id));
            Ok(Some(many(siblings.count().await?)))
        })
    })
    .await?;
    let answers = Post::comments.aggregate(Comment::replies.count().sum());
    holds(word, "the sum of how many", answers, |word, post| {
        Box::pin(async move {
            let mut sum = None;
            for comment in on(word, &post).all().await? {
                let count = many(replies(word, &comment).count().await?);
                sum = Some(sum.unwrap_or(0) + count);
            }
            Ok(sum)
        })
    })
    .await?;
    let latest = Comment::latest_reply.select(Comment::id);
    let latest = Post::comments.aggregate(latest.max());
    holds(word, "the greatest of the first", latest, |word, post| {
        Box::pin(async move {
            let mut greatest = None;
            for comment in on(word, &post).all().await? {
                let last = replies(word, &comment).order_by(Comment::id.desc());
                greatest = greatest.max(last.select(Comment::id).one().await?);
            }
            Ok(greatest)
        })
    })
    .await
}

#[tokio::test]
async fn a_value_of_a_relation_is_what_a_select_of_its_rows_answers() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(REPLIES).await;
    for (place, caller) in CALLERS.into_iter().enumerate() {
        for word in words(&caller()) {
            let held = unit(lab.pool(), caller(), every_value(*word)).await;
            assert!(held.is_ok(), "{place}: {word:?}: {held:?}");
        }
    }
}

/// `mal`, 5, is banned, and out of the reach of one who reads the authors who are not.
fn editor_of_unbanned() -> For {
    For::Caller(ability(|rules| {
        rules.can((Read, Update, Create), Post);
        rules.can(Read, Author).when(Author::banned.eq(false));
    }))
}

/// The name of who wrote it, as a title.
fn by_line() -> Expression<Post, String> {
    let name = Post::author.select(Author::name);
    expression!("coalesce({name}, 'nobody')" as String)
}

/// By an update of one and of many, and of what an upsert meets. 110 is by `ada`, 120 by `bob`, deleted,
/// and 150 by `mal`.
#[tokio::test]
async fn a_write_sets_what_its_caller_may_read_of_a_relation() {
    let lab = Lab::holding(BLOG).await;
    let new = |slug: &str| NewPost {
        slug: slug.into(),
        title: "New".into(),
    };
    let set = unit(lab.pool(), editor_of_unbanned(), async {
        let mut one = Vec::new();
        for id in [110, 120, 150] {
            one.push(
                Repo::<Post>::update(id)
                    .set(Post::title, by_line())
                    .await?
                    .title,
            );
        }
        assert_eq!(one, ["ada", "nobody", "nobody"]);
        let of_two = Repo::<Post>::update_many(Post::id.gte(200)).set(Post::title, by_line());
        of_two.await?;
        let titles = Repo::<Post>::scoped(Read).filter(Post::id.gte(200));
        let titles = titles.order_by(Post::id.asc()).select(Post::title);
        let titles = titles.all().await?;
        assert_eq!(
            titles,
            ["nobody", "ada", "nobody", "eve", "nobody", "nobody"]
        );
        let reset = || Repo::<Post>::update_many(Condition::always()).set(Post::title, "Old");
        let retitled = || {
            let titled = Repo::<Post>::scoped(Read).filter(Post::title.ne("Old"));
            let titled = titled.order_by(Post::id.asc());
            titled.select((Post::id, Post::title)).all()
        };
        reset().await?;
        let met = Repo::insert(new("p150")).set(Post::org_id, 1);
        let met = met.set(Post::author_id, 1).or_update(Post::slug);
        met.set(Post::title, by_line()).await?;
        assert_eq!(retitled().await?, [(150, "nobody".to_owned())]);
        reset().await?;
        let met = Repo::<Post>::insert_many([new("p110"), new("p120"), new("p150")]);
        let met = met.set(Post::org_id, 1).set(Post::author_id, 1);
        let met = met.or_update(Post::slug).set(Post::title, by_line());
        met.await?;
        let model = [(110, "ada"), (120, "nobody"), (150, "nobody")];
        assert_eq!(
            retitled().await?,
            model.map(|(id, title)| (id, title.to_owned()))
        );
        // The first of them, in an order of what they may read of it: 230 and 130 are by `eve`.
        let first = Repo::<Post>::update_many(Post::id.gt(0)).set(Post::title, "First");
        let name = Post::author.select(Author::name);
        let first = first.order_by(name.desc().nulls_last()).limit(2);
        assert_eq!(first.await?, 2);
        let first = Repo::<Post>::scoped(Read).filter(Post::title.eq("First"));
        let first = first.order_by(Post::id.asc()).select(Post::id);
        assert_eq!(first.all().await?, [130, 230]);
        Ok(())
    });
    set.await.expect("titles");
}

/// Whether a row meets a condition is a value beside another, held to who asks: a column becomes it, is
/// compared with it, and one written by hand reads it. Each author wrote posts, and the caller reads those
/// of 3 alone.
#[tokio::test]
async fn a_condition_is_set_and_compared_as_what_it_answers() {
    let lab = Lab::holding(BLOG).await;
    let caller = For::Caller(ability(|rules| {
        rules.can((Read, Update), Author);
        rules.can(Read, Post).when(Post::author_id.eq(3));
    }));
    let set = unit(lab.pool(), caller, async {
        let wrote = || Author::posts.exists();
        let authors = || Repo::<Author>::scoped(Read);
        let by_id = |met: Condition<Author>| {
            let met = authors().filter(met).order_by(Author::id.asc());
            met.select(Author::id).all()
        };
        // `mal`, 5, alone is banned, and 3 alone wrote one they read.
        assert_eq!(by_id(Author::banned.ne(wrote())).await?, [3, 5]);
        assert_eq!(by_id(Author::banned.eq(wrote())).await?, [1]);
        let met = wrote();
        let by_hand = condition!("{Author::banned} IS DISTINCT FROM {met}");
        assert_eq!(by_id(by_hand).await?, [3, 5]);
        // Of who wrote none it is unknown, which is a no.
        let far = || Author::posts.aggregate(Post::id.max()).gt(0);
        assert_eq!(by_id(Author::banned.eq(far())).await?, [1]);
        assert_eq!(by_id(!Author::banned.ne(far())).await?, [1]);
        let one = Repo::<Author>::update(1).set(Author::banned, wrote());
        assert!(!one.await?.banned);
        let many = Repo::<Author>::update_many(Condition::always());
        many.set(Author::banned, wrote()).await?;
        assert_eq!(by_id(Author::banned.eq(true)).await?, [3]);
        Ok(())
    });
    set.await.expect("whether each wrote one they read");
}

/// A row it is asked of in an order that is not sent tells nothing of it.
#[tokio::test]
async fn an_order_no_statement_sends_asks_for_no_column() {
    let lab = Lab::holding(BLOG).await;
    let caller = For::Caller(ability(|rules| {
        rules.can(Read, Post);
        let told = (Comment::id, Comment::post_id);
        rules.can(Read, Comment).fields(told);
    }));
    let read = unit(lab.pool(), caller, async {
        let by_body = || Post::comments.order_by(Comment::body.asc());
        let posts = || Repo::<Post>::scoped(Read);
        let read = posts().filter(by_body().has(Comment::id.gt(0)));
        let read = read.with(by_body().count()).all().await?;
        assert!(!read.is_empty() && read.iter().all(|(_, many)| *many > 0));
        let first = posts().with(by_body().limit(1).count()).all().await;
        assert_eq!(forbidden(first), ["body"]);
        Ok(())
    });
    read.await.expect("answers");
}

/// The posts by `eve`, of org 2, are asked for as their writer asked: she is no author to one of org 1.
#[tokio::test]
async fn a_write_that_finds_no_row_its_caller_may_see_answers_that_none_is_there() {
    let lab = Lab::holding(BLOG).await;
    let caller = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, (Author, Post));
            org.can((Update, Delete), Post);
        }))
    };
    let by_eve: [fn() -> Condition<Post>; 2] = [
        || Post::author.select(Author::name).eq("eve"),
        || Post::author.has(Author::name.eq("eve")),
    ];
    for by_eve in by_eve {
        // A key it gives is asked of again where nothing was written.
        let many = Repo::<Post>::update_many(by_eve()).set(Post::author_id, 1);
        let many = unit(lab.pool(), caller(), many.into_future()).await;
        assert_eq!(many.expect("none is there"), 0);
        for way in [
            Repo::<Post>::delete_many,
            Repo::<Post>::soft_delete_many,
            Repo::<Post>::restore_many,
        ] {
            let taken = unit(lab.pool(), caller(), way(by_eve()).into_future()).await;
            assert_eq!(taken.expect("none is there"), 0);
        }
    }
}

#[tokio::test]
async fn groups_are_ordered_by_a_relation_whose_key_is_theirs() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE post SET status = 'published' WHERE id = 110")
        .await;
    let caller = For::Caller(ability(|rules| {
        rules.can(Read, (Author, Post, Comment));
    }));
    let read = unit(lab.pool(), caller, async {
        let posts = || Repo::<Post>::scoped(Read).filter(Post::author_id.is_not_null());
        let name = || Post::author.select(Author::name);
        let names = posts().group_by(name());
        let names = names.order_by(name().asc().nulls_last()).all().await?;
        let names: Vec<_> = names.iter().map(Option::as_deref).collect();
        assert_eq!(names, [Some("ada"), Some("eve"), Some("mal"), None]);
        let authors = posts().group_by(Post::author_id);
        let authors = authors.order_by(name().desc().nulls_last());
        let authors = authors.order_by(Post::author_id.asc().nulls_last());
        let authors = authors.all().await?;
        assert_eq!(authors, [Some(5), Some(3), Some(1), Some(2), Some(4)]);
        // One is put in the order of a list as a column of theirs is.
        let status = || Comment::post.select(Post::status);
        let comments = || Repo::<Comment>::scoped(Read);
        let said = || status().in_order_of([PostStatus::Published, PostStatus::Draft]);
        let grouped = comments().group_by(status()).order_by(said()).all().await?;
        let expected = [Some(PostStatus::Published), Some(PostStatus::Draft), None];
        assert_eq!(grouped, expected);
        let sides = comments()
            .select(status())
            .union(comments().select(status()));
        assert_eq!(sides.order_by(said()).all().await?, expected);
        let every_case = || name().ignore_case();
        let named = posts().group_by(every_case());
        let named = named.order_by(every_case().in_order_of(["MAL", "Eve"]));
        let named = named.having(name().max().is_not_null()).all().await?;
        assert_eq!(
            named,
            ["mal", "eve", "ada"].map(|name| Some(name.to_owned()))
        );
        for by in [name().asc().nulls_last(), name().in_order_of(["mal"])] {
            let status = posts().group_by(Post::status).order_by(by).all().await;
            let why = format!("{:?}", status.expect_err("no key of theirs"));
            assert!(
                why.contains("an order of groups goes by one of their keys"),
                "{why}"
            );
        }
        // What they add up to, though no key says it.
        let most = posts()
            .group_by(Post::org_id)
            .order_by(Post::author.select(Author::id).max().desc().nulls_last());
        assert_eq!(most.all().await?.len(), 2);
        Ok(())
    });
    read.await.expect("ordered");
}

/// Deleting a row makes a value of it null, or counts one less, which opens as much as it closes.
#[tokio::test]
async fn a_rule_asks_no_value_of_a_relation() {
    let lab = Lab::holding(BLOG).await;
    let rules: [fn() -> Condition<Post>; 8] = [
        || Post::comments.count().lt(3),
        || !Post::comments.count().gte(3),
        || Post::author.select(Author::name).is_null(),
        || Post::author.select(Author::name).eq("ada"),
        || Post::author.has(Author::posts.count().gt(0)),
        || {
            let unanswered = Comment::replies.count().eq(0);
            Post::comments.filter(unanswered).exists()
        },
        || {
            let writers = Repo::<Author>::unscoped().filter(Author::posts.count().gt(1));
            Post::author_id.is_in(writers.select(Author::id))
        },
        // False once a post is deleted, which a rule would find among them.
        || {
            let known = Repo::<Author>::unscoped().filter(Author::id.eq(1));
            Post::author.has(Author::banned.is_in(known.select(Author::posts.exists())))
        },
    ];
    for (place, rule) in rules.into_iter().enumerate() {
        for barred in [false, true] {
            let caller = For::Caller(ability(|of| {
                if barred {
                    of.can(Read, Post);
                    of.cannot(Read, Post).when(rule());
                } else {
                    of.can(Read, Post).when(rule());
                }
            }));
            // The row is there beside each post, whose value a rule would else find.
            let read = Repo::<Post>::scoped(Read).with(Post::author);
            let read = unit(lab.pool(), caller, read.all()).await;
            let Err(Failed::Repo(why)) = read else {
                panic!("{place}, barred: {barred}: read")
            };
            let why = format!("{why:?}");
            let refused = ["a rule asks a relation by", "a rule asks a condition by"];
            let refused = refused.iter().any(|by| why.contains(by));
            assert!(refused, "{place}: {why}");
        }
    }
}

#[tokio::test]
async fn a_value_of_a_relation_is_compared_and_named_as_a_column_is() {
    let lab = Lab::holding(BLOG).await;
    let everyone = || {
        For::Caller(ability(|rules| {
            rules.can(Read, (Author, Post, Comment));
        }))
    };
    let read = unit(lab.pool(), everyone(), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.asc());
        let named = || Post::author.select(Author::name.ignore_case());
        let hers = posts().filter(named().eq("ADA")).select(Post::id);
        assert_eq!(hers.all().await?, [110, 210]);
        let hers = named().in_order_of(["ADA"]);
        let hers = Repo::<Post>::scoped(Read).order_by(hers).select(Post::id);
        let hers = hers.limit(2).all().await?;
        assert_eq!(hers, [110, 210]);
        // A name is the nearest row's: an author has a `name`, and the post around a `title`.
        let of_one = posts().filter(Post::id.eq(110));
        let said = Post::author.select(expression!("name || ' ' || title" as String));
        assert_eq!(
            of_one.select(said).all().await?,
            [Some("ada Post 110".to_owned())]
        );
        // Two texts of a union sort alike, and its order goes by what its sides answer.
        let name = || Post::author.select(Author::name);
        let sides = || posts().select(name()).union(posts().select(name()));
        let names = sides().order_by(name().asc().nulls_last()).limit(2);
        let names = names.all().await?;
        assert_eq!(names, [Some("ada".to_owned()), Some("eve".to_owned())]);
        Ok(())
    });
    read.await.expect("answers");
    // Asked of whoever reads the row each is of.
    let half = For::Caller(ability(|rules| {
        rules.can(Read, Post).fields((Post::id, Post::author_id));
        rules.can(Read, Author).fields(Author::org_id);
    }));
    let refused = unit(lab.pool(), half, async {
        let posts = || Repo::<Post>::scoped(Read);
        let said = |said| async { forbidden(posts().with(said).all().await) };
        let name = Post::author.select(expression!("upper(name)" as String));
        assert_eq!(said(name).await, ["name"]);
        let title = Post::author.select(expression!("upper(title)" as String));
        assert_eq!(said(title).await, ["title"]);
        Ok(())
    });
    refused.await.expect("refusals");
}

/// Each, whatever is unknown of a row: 100 and 200 are by nobody, and `bob`, by whom 120 is, is deleted.
const CONDITIONS: [fn() -> Condition<Post>; 14] = [
    || Post::author_id.eq(1),
    || !Post::author_id.eq(1),
    || condition!("{Post::author_id} > 1"),
    || !condition!("{Post::author_id} > 1"),
    || Post::author_id.is_null(),
    || Post::status.eq(PostStatus::Draft) | Post::author_id.gt(3),
    || Post::author.has(Author::name.eq("ada")),
    || !Post::author.exists(),
    || Post::comments.exists(),
    || Post::comments.count().gt(1),
    || Post::author.select(Author::name).gt("b"),
    || !Post::author.select(Author::name).gt("b"),
    || {
        let banned = Repo::<Author>::scoped(Read).filter(Author::banned.eq(true));
        Post::author_id.not_in(banned.select(Author::id))
    },
    Condition::never,
];

#[tokio::test]
async fn a_condition_answers_whether_each_row_meets_it() {
    let lab = Lab::holding(BLOG).await;
    for caller in CALLERS {
        let caller = match caller() {
            For::Job => continue,
            caller => caller,
        };
        let held = unit(lab.pool(), caller, async {
            for (place, met) in CONDITIONS.into_iter().enumerate() {
                let posts = || Repo::<Post>::scoped(Read);
                let by_id = || posts().order_by(Post::id.asc());
                let every = by_id().select(Post::id).all().await?;
                let kept = by_id().filter(met()).select(Post::id).all().await?;
                let told: Vec<_> = every.iter().map(|id| (*id, kept.contains(id))).collect();
                assert_eq!(
                    by_id().select((Post::id, met())).all().await?,
                    told,
                    "{place}"
                );
                let beside = by_id().with(met()).all().await?.into_iter();
                let beside: Vec<_> = beside.map(|(post, met)| (post.id, met)).collect();
                assert_eq!(beside, told, "{place}");
                let mut last = told.clone();
                last.sort_by_key(|(id, met)| (*met, *id));
                let after = posts().order_by(met().asc()).order_by(Post::id.asc());
                assert_eq!(
                    after.select((Post::id, met())).all().await?,
                    last,
                    "{place}"
                );
                last.sort_by_key(|(id, met)| (Reverse(*met), *id));
                let first = posts().order_by(met().desc()).order_by(Post::id.asc());
                let first = first.limit(3).with(met()).all().await?.into_iter();
                let first: Vec<_> = first.map(|(post, met)| (post.id, met)).collect();
                assert_eq!(first, last[..last.len().min(3)], "{place}");
                // A select holds its caller: the key and the order take the one condition.
                let (by, most) = (met(), Post::id.count().gt(3));
                let groups = posts()
                    .group_by(by.clone())
                    .with(Post::id.count())
                    .with(most.clone());
                let groups = groups.order_by(by.desc()).all().await?;
                let mut model = Vec::new();
                for of in [true, false] {
                    let many = told.iter().filter(|(_, met)| *met == of).count();
                    if many > 0 {
                        model.push((of, many as i64, many > 3));
                    }
                }
                assert_eq!(groups, model, "{place}");
                let most = posts().filter(met()).aggregate(most).await?;
                assert_eq!(most, kept.len() > 3, "{place}");
                // Of the one a comment is on, where there is one.
                let on = || Comment::post.select(met());
                let comments = || Repo::<Comment>::scoped(Read);
                let of = comments().select((Comment::post_id, on())).all().await?;
                assert!(!of.is_empty());
                for (post, met) in of {
                    let model = told.iter().find(|(id, _)| *id == post);
                    assert_eq!(met, model.map(|(_, met)| *met), "{place}");
                }
                let beside = comments().with(Comment::post.with(met())).all().await?;
                for (comment, post) in beside {
                    let post = post.map(|(post, met)| (post.id, met));
                    let model = told.iter().find(|(id, _)| *id == comment.post_id);
                    assert_eq!(post, model.copied(), "{place}");
                }
            }
            Ok(())
        });
        held.await.expect("answers");
    }
}

/// What posts are kept by and put in order by, and whether their author, read beside them, says it.
type Asked = (fn() -> Condition<Post>, fn() -> OrderBy<Post, Said>, bool);

const ASKED: [Asked; 11] = [
    (every, || writer().desc().nulls_last(), true),
    (every, || writer().asc().nulls_first(), true),
    (every, || writer().in_order_of(["mal", "ada"]), true),
    (every, || named_any_case().in_order_of(["MAL", "ADA"]), true),
    (|| writer().eq("ada"), first, true),
    (|| !writer().eq("ada"), first, true),
    (|| writer().is_null() | Post::id.gt(140), first, true),
    // Computed of one that is not there, it would not be null.
    (
        every,
        || {
            Post::author
                .select(Author::banned.eq(true))
                .desc()
                .nulls_last()
        },
        false,
    ),
    (
        every,
        || {
            Post::author
                .select(Author::posts.count())
                .asc()
                .nulls_first()
        },
        false,
    ),
    // By its own names, and one of the post around.
    (
        every,
        || {
            Post::author
                .select(expression!("name || title" as String))
                .asc()
                .nulls_first()
        },
        false,
    ),
    // Of other rows than those beside.
    (
        every,
        || {
            let some = Post::author.filter(Author::banned.eq(false));
            some.select(Author::name).asc().nulls_first()
        },
        false,
    ),
];

fn every() -> Condition<Post> {
    Condition::always()
}

fn first() -> OrderBy<Post, Said> {
    Post::id.asc()
}

fn writer() -> Expression<Post, Option<String>> {
    Post::author.select(Author::name)
}

fn named_any_case() -> Expression<Post, Option<String>> {
    Post::author.select(Author::name.ignore_case())
}

/// It answers as the select that joins nothing does, and names their table no more than the join.
#[tokio::test]
async fn a_value_of_a_row_joined_beside_is_read_off_it() {
    let lab = Lab::holding(BLOG).await;
    for caller in CALLERS {
        let read = unit(lab.pool(), caller(), async {
            for word in words(&caller()) {
                let named = |asked: &RepoSelect<Post, (Post, Option<Author>)>| {
                    let sent = asked.clone().statement()?;
                    Ok::<_, RepoError>(sent.text().matches("\"author\" AS").count())
                };
                let joined = named(&posts(*word).with(Post::author))?;
                for (place, (kept, order, off)) in ASKED.into_iter().enumerate() {
                    let asked = || posts(*word).filter(kept()).order_by(order());
                    let beside = asked().order_by(Post::id.asc()).with(Post::author);
                    assert_eq!(named(&beside)? == joined, off, "{place}, {word:?}");
                    let beside = beside.all().await?.into_iter();
                    let beside: Vec<_> = beside.map(|(post, _)| post.id).collect();
                    let alone = asked().order_by(Post::id.asc()).select(Post::id);
                    assert_eq!(beside, alone.all().await?, "{place}, {word:?}");
                }
            }
            Ok(())
        });
        read.await.expect("rows");
    }
}

/// The server may make an inner join of the one a value reads, and then compute what reads it, or put it
/// in an order, before what holds that row to its reader, which costs more here.
#[tokio::test]
async fn a_row_joined_beside_fails_nothing_its_caller_may_not_reach() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("ANALYZE").await;
    let by_mal = || Author::posts.has(Post::author_id.eq(5));
    let readers: [fn(&mut RowRules<'_>); 2] = [
        |rules| rules.can(Read, (Post, Comment)),
        |rules| rules.tenant(1).can(Read, (Post, Comment)),
    ];
    for plan in PLANS {
        set(&mut lab, plan).await;
        for reader in readers {
            // `mal`, 5, is out of reach, and would fail it.
            let caller = For::Caller(ability(|rules| {
                reader(rules);
                rules.can(Read, Author).when(!by_mal());
            }));
            let read = unit(lab.pool(), caller, async {
                let id = Post::author.select(Author::id);
                let of_slot = expression!("10 / ({id} - 5)" as Option<i64>);
                let of_one = Post::author.select(expression!("10 / ({Author::id} - 5)" as i64));
                for (each, word) in [
                    (&of_slot, Word::Scoped),
                    (&of_slot, Word::Tombstones),
                    (&of_one, Word::Tombstones),
                ] {
                    let kept = posts(word).filter(each.clone().lt(0)).with(Post::author);
                    let kept = kept.all().await?;
                    assert!(!kept.is_empty());
                    assert!(kept.iter().all(|(_, author)| author.is_some()));
                    let by_some = posts(word).filter(writer().gt(""));
                    let ordered = by_some.clone().order_by(each.clone().asc().nulls_last());
                    let ordered = ordered.with(Post::author);
                    assert_eq!(ordered.clone().limit(1).all().await?.len(), 1);
                    assert_eq!(ordered.all().await?.len(), by_some.all().await?.len());
                }
                Ok(())
            });
            let read = read.await;
            assert!(read.is_ok(), "{plan}: {read:?}");
        }
    }
}

/// What the ids of an author's posts add up to.
fn added_up() -> Expression<Author, Option<i64>> {
    Author::posts.aggregate(Post::id.sum())
}

/// The same of the author of a post, asked by it.
fn added_up_by_its_author() -> Expression<Post, Option<i64>> {
    Post::author.select(added_up())
}

/// The server adds integers up in a type past theirs, and fails as it casts the sum.
#[tokio::test]
async fn a_sum_past_an_integer_fails_no_row_its_caller_may_not_reach() {
    let mut lab = Lab::holding(BLOG).await;
    // `mal`, 5, wrote two whose sum no `i64` holds.
    lab.execute(
        "INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
         SELECT id, 1, 5, id::text, 'far', now(), now()
         FROM generate_series(9000000000000000000, 9000000000000000001) id",
    )
    .await;
    let readers: [fn(&mut RowRules<'_>); 2] = [
        |rules| {
            let by_hers = Author::posts.has(Post::id.eq(110));
            rules.can(Read, Author).when(by_hers);
        },
        |rules| {
            rules
                .can(Read, Author)
                .when(!Author::posts.has(Post::id.eq(150)));
        },
    ];
    // The second is met by those who wrote none, and each other by those who wrote some.
    let asked: [fn() -> Condition<Author>; 5] = [
        || added_up().gt(0),
        || added_up().is_null(),
        || Author::posts.aggregate(Post::id.sum().gt(0)).eq(true),
        || Author::posts.has(added_up_by_its_author().gt(0)),
        || {
            Author::posts
                .aggregate(added_up_by_its_author().max())
                .gt(0)
        },
    ];
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (reader, rules) in readers.iter().enumerate() {
            let caller = For::Caller(ability(|of| {
                of.can(Read, Post);
                rules(of);
            }));
            let read = unit(lab.pool(), caller, async {
                let authors = || Repo::<Author>::scoped(Read);
                let writers = authors().filter(Author::posts.exists()).count().await?;
                let none = authors().count().await? - writers;
                for (place, condition) in asked.iter().enumerate() {
                    let met = authors().filter(condition());
                    let model = if place == 1 { none } else { writers };
                    assert_eq!(met.clone().count().await?, model, "{place}");
                    assert_eq!(met.all().await?.len() as u64, model, "{place}");
                }
                let most = authors().order_by(added_up().desc().nulls_last()).limit(1);
                assert_eq!(most.with(Author::latest_post).all().await?.len(), 1);
                Ok(())
            });
            let read = read.await;
            assert!(read.is_ok(), "{plan}: {reader}: {read:?}");
        }
    }
}

/// A row is joined to one, and to that one alone: another is asked of its own.
#[tokio::test]
async fn a_value_is_read_off_the_row_joined_to_its_own() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(REPLIES).await;
    let everyone = For::Caller(ability(|rules| {
        rules.can(Read, (Author, Post, Comment));
    }));
    let read = unit(lab.pool(), everyone, async {
        // A reply is pinned by nobody, and what it answers by some.
        let pinner = || Comment::pinner.select(Author::id);
        let comments = || {
            let comments = Repo::<Comment>::scoped(Read);
            comments
                .order_by(pinner().asc().nulls_first())
                .order_by(Comment::id.asc())
        };
        let alone = comments().select(Comment::id).all().await?;
        let beside = comments().with(Comment::replied.with(Comment::pinner));
        let beside = beside.all().await?.into_iter();
        let beside: Vec<_> = beside.map(|(comment, _)| comment.id).collect();
        assert_eq!(beside, alone);
        // What is asked of a joined row reads none that is joined after it.
        let on = |post: Condition<Post>| {
            let post = Comment::post.filter(post).with(Post::author);
            let comments = Repo::<Comment>::scoped(Read).order_by(Comment::id.asc());
            comments.with(post).all()
        };
        let read = on(writer().eq("ada")).await?;
        let read: Vec<_> = read.iter().map(|(_, post)| post.is_some()).collect();
        let model = on(Post::author.has(Author::name.eq("ada"))).await?;
        let model: Vec<_> = model.iter().map(|(_, post)| post.is_some()).collect();
        assert!(read.contains(&true));
        assert_eq!(read, model);
        Ok(())
    });
    read.await.expect("rows");
}
