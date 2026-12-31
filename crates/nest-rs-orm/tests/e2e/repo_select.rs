//! Covers `src/repo_select.rs`: what a caller of each org is answered, and what they are not.

use std::pin::Pin;

use nest_rs_authz::{Create, Delete, Manage, Read, Update, with_ability};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    BelongsTo, Column, Condition, Entity, Expression, Kept, Writable,
};
use nest_rs_database::{TransactionPolicy, after_commit};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{column_enum, condition, entity, expression};
use nest_rs_testing::{LogCapture, printed};
use tokio::sync::oneshot;

use crate::BLOG;
use crate::accounts::{ACCOUNTS, Account, Badge, ExternalAccount, Session};
use crate::blog::{
    Author, Comment, Failed, For, Post, PostStatus, Vote, ability, unit, unit_under, unknown,
};
use crate::countries::{COUNTRIES, Country, Customer, NewCustomer};
use crate::lab::Lab;

/// One who reads and deletes the posts of `org`.
pub(crate) fn of(org: i64) -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(org);
        org.can((Read, Delete), Post);
        org.can(Read, Author);
    }))
}

async fn ids(lab: &Lab, of: For, select: RepoSelect<Post>) -> Vec<i64> {
    let read = unit(lab.pool(), of, select.order_by(Post::id.asc()).all()).await;
    read.expect("rows").iter().map(|post| post.id).collect()
}

#[tokio::test]
async fn each_org_reads_its_own_rows_and_the_deleted_ones_where_it_says_so() {
    let lab = Lab::holding(BLOG).await;
    let live = [0, 10, 20, 30, 40, 50];
    for org in [1, 2] {
        let live = live.map(|by| 100 * org + by);
        let every: Vec<i64> = live.iter().flat_map(|id| [*id, id + 1]).collect();
        assert_eq!(ids(&lab, of(org), Repo::scoped(Read)).await, live);
        assert_eq!(ids(&lab, of(org), Repo::with_tombstones(Read)).await, every);
        assert_eq!(ids(&lab, of(org), Repo::scoped(Delete)).await, every);
        assert_eq!(
            ids(&lab, of(org), Repo::unscoped().limit(None)).await.len(),
            12
        );
        let everyones = ids(&lab, of(org), Repo::unscoped().with_tombstones()).await;
        assert_eq!(everyones.len(), 24);
    }
}

#[tokio::test]
async fn a_row_its_caller_may_not_read_is_answered_as_one_that_is_not_there() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of(1), async {
        let own = Repo::<Post>::find_by_id(110).await?;
        let mut others = Vec::new();
        for id in [210, 111, 999] {
            others.push(Repo::<Post>::find_by_id(id).await?.map(|post| post.slug));
        }
        let of_eve = Repo::scoped(Read).filter(Post::author.has(Author::name.eq("eve")));
        let all_but_eves = Repo::scoped(Read).filter(!Post::author.has(Author::name.eq("eve")));
        Ok((own, others, of_eve.one().await?, all_but_eves.all().await?))
    })
    .await;
    let (own, others, of_eve, all_but_eves) = read.expect("answers");
    assert_eq!(own.expect("its own").slug, "p110");
    assert_eq!(others, [const { None::<String> }; 3]);
    // 130 is a post of org 1 by `eve`, of org 2: its reader learns nothing of her.
    assert!(of_eve.is_none(), "{of_eve:?}");
    assert_eq!(all_but_eves.len(), 6);
}

/// A country's code is no key of it: what finds one, what a write asks for and what holds a delete
/// back go by it all the same.
#[tokio::test]
async fn a_row_is_found_by_the_column_its_relation_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(COUNTRIES).await;
    let of = || {
        For::Caller(ability(|rules| {
            rules.can((Create, Read), Customer);
            rules
                .can((Read, Delete), Country)
                .when(Country::code.ne("it"));
        }))
    };
    let kept = unit(lab.pool(), of(), async {
        let read = Repo::<Country>::scoped(Read).all().await?;
        let read: Vec<_> = read
            .iter()
            .map(|it| (it.id, &*it.code, &*it.name))
            .collect();
        assert_eq!(read, [(1, "fr", "France")]);
        let french = Repo::<Customer>::scoped(Read)
            .filter(Customer::country.has(Country::name.eq("France")))
            .all();
        assert_eq!(ids_of(&french.await?), [10]);
        let each = Repo::<Customer>::scoped(Read).order_by(Customer::id.asc());
        let each = each.with(Customer::country).all().await?;
        let each: Vec<_> = each
            .iter()
            .map(|(it, of)| (it.id, of.as_ref().map(|of| &*of.name)))
            .collect();
        assert_eq!(each, [(10, Some("France")), (11, None), (12, None)]);
        assert_eq!(named("fr").await?.country_code.as_deref(), Some("fr"));
        Ok(())
    });
    kept.await.expect("what stands");
    for code in ["it", "zz"] {
        let Err(Failed::Repo(met)) = unit(lab.pool(), of(), named(code)).await else {
            panic!("a country its caller does not read: {code}");
        };
        assert_eq!(unknown::<()>(Err(met)), ["country_code"], "{code}");
    }
    let held = unit(lab.pool(), of(), Repo::<Country>::delete(1)).await;
    assert!(
        matches!(held, Err(Failed::Repo(RepoError::ForeignKeyViolation(_)))),
        "{held:?}"
    );
}

/// The posts of org 1 are one by each author and one by nobody, and their reader reads two of
/// these authors: `bob` and `dan` are deleted, and `eve` is of org 2.
#[tokio::test]
async fn a_related_row_out_of_reach_takes_no_row_away() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.desc());
        let alone = |posts: Vec<Post>| -> Vec<i64> { posts.iter().map(|post| post.id).collect() };
        type Named = Vec<(i64, Option<String>)>;
        let named = |posts: Vec<(Post, Option<Author>)>| -> Named {
            let name = |(post, author): (Post, Option<Author>)| (post.id, author.map(|it| it.name));
            posts.into_iter().map(name).collect()
        };
        let every = named(posts().with(Post::author).all().await?);
        let (ada, mal) = (Some("ada".to_owned()), Some("mal".to_owned()));
        assert_eq!(
            every,
            [
                (150, mal),
                (140, None),
                (130, None),
                (120, None),
                (110, ada),
                (100, None),
            ]
        );
        assert_eq!(
            alone(posts().all().await?),
            every.iter().map(|it| it.0).collect::<Vec<_>>()
        );
        for page in 0..4 {
            let of = |posts: RepoSelect<Post>| posts.limit(2).offset(2 * page);
            let with = named(of(posts()).with(Post::author).all().await?);
            let ids: Vec<i64> = with.iter().map(|it| it.0).collect();
            assert_eq!(alone(of(posts()).all().await?), ids, "page {page}");
        }
        // Whose name she asks for is asked of the related row alone.
        let ada = || Post::author.filter(Author::name.eq("ada"));
        let with = named(posts().with(ada()).all().await?);
        assert_eq!((with.len(), with[0].1.as_deref()), (6, None));
        let one = posts().filter(ada().exists()).with(ada()).one().await?;
        assert_eq!(one.expect("hers").1.expect("herself").name, "ada");
        let by_id = Repo::<Post>::scoped(Read)
            .with(Post::author)
            .find_by_id(130);
        assert!(matches!(by_id.await?, Some((_, None))));
        Ok(())
    });
    kept.await.expect("what stands");
}

/// Each member of a row, and what is read beside it, are told apart where they are missing.
#[tokio::test]
async fn a_row_is_read_with_each_it_points_to_and_what_these_do() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, pinned_by, body) VALUES
             (1, 1, 110, NULL, 5, 'first'), (2, 1, 210, 1, NULL, 'second'),
             (3, 1, 120, 2, 1, 'third'), (4, 1, 150, 1, 1, 'fourth')",
    )
    .await;
    let kept = unit(lab.pool(), of_all(1), async {
        let comments = Repo::<Comment>::scoped(Read)
            .filter(Comment::id.lt(5))
            .order_by(Comment::id.asc())
            .with(Comment::post.with(Post::author))
            .with(Comment::replied.with(Comment::replied.with(Comment::pinner)))
            .with(Comment::pinner);
        let said: Vec<_> = comments.all().await?;
        let author = |it: &Option<Author>| it.as_ref().map(|it| it.name.clone());
        let said: Vec<_> = said
            .iter()
            .map(|(comment, post, replied, pinner)| {
                let post = post.as_ref().map(|(post, by)| (post.id, author(by)));
                let replied = replied.as_ref().map(|(first, before)| {
                    let before = before.as_ref();
                    (first.id, before.map(|(it, pinner)| (it.id, author(pinner))))
                });
                (comment.id, post, replied, author(pinner))
            })
            .collect();
        let named = |name: &str| Some(name.to_owned());
        assert_eq!(
            said,
            [
                (1, Some((110, named("ada"))), None, named("mal")),
                // Its post is of org 2.
                (2, None, Some((1, None)), None),
                (
                    3,
                    Some((120, None)),
                    Some((2, Some((1, named("mal"))))),
                    named("ada")
                ),
                (4, Some((150, named("mal"))), Some((1, None)), named("ada")),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// How many reads were sent so far.
pub(crate) fn reads(logs: &LogCapture) -> usize {
    let sent = logs.find(ORM, "statement");
    let sent = sent.iter().filter_map(|line| line.field("text"));
    sent.filter(|text| text.starts_with("SELECT ")).count()
}

pub(crate) fn posts_of(posts: &[Post]) -> Vec<i64> {
    posts.iter().map(|post| post.id).collect()
}

/// However many parents there are, and none where none holds a key or no rule opens the entity.
#[tokio::test]
async fn the_rows_of_every_parent_come_in_one_statement() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO author (id, org_id, name) SELECT id, 1, 'more' FROM generate_series(10, 59) id;
         INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
         SELECT 1000 + id * 10 + n, 1, id, format('m%s-%s', id, n), 'More', now(), now()
         FROM generate_series(10, 59) id, generate_series(1, 2) n",
    )
    .await;
    let kept = unit(lab.pool(), of(1), async {
        for (count, among) in [
            (1, Author::id.eq(1)),
            (50, Author::name.eq("more")),
            (52, Author::id.gt(0)),
        ] {
            let before = reads(&logs);
            let authors = Repo::<Author>::scoped(Read).filter(among);
            let authors = authors.order_by(Author::id.asc());
            let read = authors.with(Author::posts.order_by(Post::id.desc()));
            let read = read.all().await?;
            assert_eq!(read.len(), count);
            assert_eq!(reads(&logs) - before, 2);
            for (author, posts) in &read {
                let id = author.id;
                let own = match id {
                    1 | 5 => vec![100 + 10 * id],
                    _ => vec![1002 + id * 10, 1001 + id * 10],
                };
                assert_eq!(posts_of(posts), own, "{id}");
            }
        }
        // What a joined row's own reads go by is null where it is not there.
        let before = reads(&logs);
        let none = Repo::<Post>::scoped(Read).filter(Post::id.eq(100) | Post::id.eq(120));
        let none = none.with(Post::author.with(Author::posts.with(Post::comments)));
        assert!(none.all().await?.iter().all(|(_, author)| author.is_none()));
        assert_eq!(reads(&logs) - before, 1);
        // Its caller reads no comment at all.
        let mute = Repo::<Post>::scoped(Read)
            .with(Post::comments)
            .all()
            .await?;
        assert!(mute.iter().all(|(_, comments)| comments.is_empty()));
        assert_eq!(reads(&logs) - before, 2);
        Ok(())
    });
    kept.await.expect("what stands");
}

/// To one who reads every author and the posts of org 1, `ada` has two of three, and the latest of
/// `eve`'s, of org 2, is not hers.
#[tokio::test]
async fn a_bound_is_each_parents_own_and_counts_the_rows_their_reader_reads() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let of = || {
        For::Caller(ability(|rules| {
            rules.can(Read, Author);
            rules.tenant(1).can(Read, Post);
        }))
    };
    let kept = unit(lab.pool(), of(), async {
        let authors = || Repo::<Author>::scoped(Read).order_by(Author::id.asc());
        let last = Author::posts.order_by(Post::id.desc());
        let lists = |read: Vec<(Author, Vec<Post>)>| -> Vec<(i64, Vec<i64>)> {
            let of = |(author, posts): &(Author, Vec<Post>)| (author.id, posts_of(posts));
            read.iter().map(of).collect()
        };
        let one = lists(authors().with(last.clone().limit(1)).all().await?);
        let none = Vec::new;
        assert_eq!(
            one,
            [
                (1, vec![112]),
                (3, vec![130]),
                (5, vec![150]),
                (6, none()),
                (7, none())
            ]
        );
        let next = lists(
            authors()
                .with(last.clone().limit(5).offset(1))
                .all()
                .await?,
        );
        assert_eq!(
            next,
            [
                (1, vec![110]),
                (3, none()),
                (5, none()),
                (6, none()),
                (7, none())
            ]
        );
        let every = lists(authors().with(last).all().await?);
        assert_eq!(every[0], (1, vec![112, 110]));
        // The latest is chosen among those its declaration, its use and its reader let through.
        let latest = authors().with(Author::latest_post).all().await?;
        let latest = latest
            .iter()
            .map(|(_, post)| post.as_ref().map(|post| post.id));
        assert_eq!(
            latest.collect::<Vec<_>>(),
            [Some(112), Some(130), Some(150), None, None]
        );
        let before = Author::latest_post.filter(Post::id.lt(112));
        let before = authors().with(before).one().await?.expect("ada");
        assert_eq!(before.1.map(|post| post.id), Some(110));
        let published = lists(authors().with(Author::published_posts).all().await?);
        assert_eq!((&*published[0].1, published[1].1.len()), (&[110][..], 0));
        // One that asks for either of two keeps to them whatever else is asked.
        let either = Author::posts.filter(Post::id.eq(110) | Post::id.eq(112));
        let either = either.filter(Post::title.eq("Post 112"));
        let either = lists(authors().with(either).all().await?);
        assert_eq!(either[0], (1, vec![112]));
        assert!(either[1..].iter().all(|(_, posts)| posts.is_empty()));
        Ok(())
    });
    kept.await.expect("what stands");
}

/// Two posts share an author, whose posts, and the comments on each, are given whole to both.
#[tokio::test]
async fn a_row_several_rows_reach_is_given_whole_to_each_with_what_it_reaches() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, body) VALUES
             (1, 1, 110, NULL, 'one'), (2, 1, 110, 1, 'two'), (3, 1, 112, NULL, 'three')",
    )
    .await;
    let kept = unit(lab.pool(), of_all(1), async {
        let comments = Post::comments.order_by(Comment::id.asc()).limit(2);
        let comments = comments.with(Comment::latest_reply).with(Comment::replied);
        let posts = Author::posts.order_by(Post::id.asc()).with(comments);
        let read = Repo::<Post>::scoped(Read)
            .filter(Post::author_id.eq(1))
            .order_by(Post::id.asc())
            .with(Post::author.with(posts).with(Author::latest_post))
            .with(Post::comments.order_by(Comment::id.desc()))
            .all()
            .await?;
        let told: Vec<_> = read
            .iter()
            .map(|(post, author, comments)| {
                let (author, posts, latest) = author.as_ref().expect("ada");
                let posts: Vec<_> = posts
                    .iter()
                    .map(|(post, comments)| {
                        let of = |it: &Option<Comment>| it.as_ref().map(|it| it.id);
                        let comments = comments.iter();
                        let comments = comments.map(|(it, last, to)| (it.id, of(last), of(to)));
                        (post.id, comments.collect::<Vec<_>>())
                    })
                    .collect();
                let own: Vec<i64> = comments.iter().map(|it| it.id).collect();
                (
                    post.id,
                    author.id,
                    posts,
                    latest.as_ref().map(|it| it.id),
                    own,
                )
            })
            .collect();
        let posts = vec![
            (110, vec![(1, Some(2), None), (2, None, Some(1))]),
            (112, vec![(3, None, None)]),
        ];
        assert_eq!(
            told,
            [
                (110, 1, posts.clone(), Some(112), vec![1100, 2, 1]),
                (112, 1, posts, Some(112), vec![3]),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// An account has badges by the id another system gives it, which is another account's own id.
#[tokio::test]
async fn what_points_to_a_row_is_read_by_the_column_it_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(ACCOUNTS).await;
    let caller = For::Caller(ability(|rules| {
        rules.can(Read, (Account, ExternalAccount, Session, Badge));
    }));
    let kept = unit(lab.pool(), caller, async {
        let accounts = Repo::<Account>::scoped(Read).order_by(Account::id.asc());
        let read = accounts.with(Account::sessions).with(Account::badges);
        let read = read.all().await?;
        let read: Vec<_> = read
            .iter()
            .map(|(it, sessions, badges)| {
                let sessions: Vec<i64> = sessions.iter().map(|it| it.id).collect();
                let badges: Vec<i64> = badges.iter().map(|it| it.id).collect();
                (it.id, sessions, badges)
            })
            .collect();
        assert_eq!(
            read,
            [
                (1, vec![10], vec![11]),
                (2, vec![20], vec![21]),
                (3, vec![], vec![])
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// A folder is within another, or within none.
#[entity]
struct Folder {
    id: i64,
    within_id: Option<i64>,
    within: BelongsTo<Folder>,
}

/// The server plans the join of a small table so that a filter on the row between, left out, still
/// brings in the one beneath: `.claude/upstream/postgresql.md`.
#[tokio::test]
async fn what_is_joined_beneath_a_row_left_out_is_left_out_with_it() {
    let mut lab = Lab::new().await;
    lab.execute(
        r#"CREATE TABLE folder (id bigint PRIMARY KEY, within_id bigint REFERENCES folder);
        INSERT INTO folder VALUES (5, NULL), (2, 5), (6, 2), (8, 6), (9, 8);
        ANALYZE folder;
        UPDATE pg_class SET reltuples = 1 WHERE oid = 'folder'::regclass"#,
    )
    .await;
    let kept = unit(lab.pool(), For::Job, async {
        let in_the_second = Folder::within.filter(Folder::within_id.eq(2));
        let up = Folder::within.with(in_the_second.with(Folder::within));
        let read = Repo::<Folder>::unscoped().order_by(Folder::id.asc());
        let read = read.with(up).all().await?;
        let read = read.into_iter().map(|(folder, up)| {
            let (up, above) = up.unzip();
            let (above, top) = above.flatten().unzip();
            let ids = [up, above, top.flatten()].map(|it| it.map(|it: Folder| it.id));
            (folder.id, ids)
        });
        assert_eq!(
            read.collect::<Vec<_>>(),
            [
                (2, [Some(5), None, None]),
                (5, [None, None, None]),
                (6, [Some(2), None, None]),
                (8, [Some(6), None, None]),
                (9, [Some(8), Some(6), Some(2)]),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// What is read beneath a list is held to the same reader as the list: 1101 is deleted, 1102 of org
/// 2, and `eve`, who pins the second, of org 2 as well.
#[tokio::test]
async fn what_is_beneath_a_list_is_its_readers_too() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, pinned_by, body) VALUES
             (1, 1, 110, 5, 'first'), (2, 1, 110, 3, 'second')",
    )
    .await;
    let kept = unit(lab.pool(), of_all(1), async {
        let comments = Post::comments.order_by(Comment::id.asc());
        let posts = Author::posts.with(comments.with(Comment::pinner));
        let read = Repo::<Author>::scoped(Read).order_by(Author::id.asc());
        let read = read.with(posts).all().await?;
        let read = read.into_iter().map(|(author, posts)| {
            let posts = posts.into_iter().map(|(post, comments)| {
                let comments = comments.into_iter();
                let comments = comments.map(|(it, pinner)| (it.id, pinner.map(|by| by.id)));
                (post.id, comments.collect::<Vec<_>>())
            });
            (author.id, posts.collect::<Vec<_>>())
        });
        assert_eq!(
            read.collect::<Vec<_>>(),
            [
                (1, vec![(110, vec![(1, Some(5)), (2, None), (1100, None)])]),
                (5, vec![(150, vec![(1500, None)])]),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// The deleted ones a select reads are its own, whatever reaches the others.
#[tokio::test]
async fn what_a_relation_reaches_is_live_whatever_the_select_reads() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of(1), async {
        let three = || {
            let ids = Post::id.eq(111) | Post::id.eq(120) | Post::id.eq(121);
            let posts = Repo::<Post>::with_tombstones(Read).filter(ids);
            posts.order_by(Post::id.asc())
        };
        let with = three().with(Post::author).all().await?;
        let with = with
            .iter()
            .map(|(post, by)| (post.id, by.as_ref().map(|it| &*it.name)));
        assert_eq!(
            with.collect::<Vec<_>>(),
            [(111, Some("ada")), (120, None), (121, None)]
        );
        let loaded = Repo::<Post>::load(three().all().await?, Post::author);
        let loaded = loaded.await?;
        let loaded = loaded.iter().map(|(_, by)| by.as_ref().map(|it| &*it.name));
        assert_eq!(loaded.collect::<Vec<_>>(), [Some("ada"), None, None]);
        let kept = three().filter(Post::author.exists()).all().await?;
        assert_eq!(kept.iter().map(|post| post.id).collect::<Vec<_>>(), [111]);
        Ok(())
    });
    kept.await.expect("what stands");
}

/// 120 is a post of org 1 by `bob`, who is deleted, and 130 one by `eve`, of org 2: asked of either,
/// their reader is told of none, as of an author who is not there.
#[tokio::test]
async fn a_parent_out_of_reach_has_no_rows() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let kept = unit(lab.pool(), of_all(1), async {
        let read =
            async |posts: RepoSelect<Post>| Ok::<_, RepoError>(posts_of(&posts.all().await?));
        let posts = || Repo::<Post>::scoped(Read);
        let every = || Repo::<Post>::with_tombstones(Read);
        let by_id = |posts: RepoSelect<Post>| posts.order_by(Post::id.asc());
        assert_eq!(read(by_id(posts().of(Author::posts, 1))).await?, [110, 112]);
        assert_eq!(
            read(by_id(every().of(Author::posts, 1))).await?,
            [110, 111, 112, 113]
        );
        for author in [2, 3, 6, 99] {
            assert_eq!(
                read(posts().of(Author::posts, author)).await?,
                [0; 0],
                "{author}"
            );
            assert_eq!(
                read(every().of(Author::posts, author)).await?,
                [0; 0],
                "{author}"
            );
        }
        let everyones = Repo::<Post>::unscoped().of(Author::posts, 3);
        assert_eq!(read(by_id(everyones)).await?, [130, 230]);

        // What the relation asks, and the order it says where no other is said.
        assert_eq!(read(posts().of(Author::published_posts, 1)).await?, [110]);
        let last = || Author::posts.order_by(Post::id.desc());
        assert_eq!(read(posts().of(last(), 1)).await?, [112, 110]);
        assert_eq!(read(by_id(posts().of(last(), 1))).await?, [110, 112]);
        assert_eq!(read(posts().of(last(), 1).limit(1).offset(1)).await?, [110]);

        // One that chooses its rows is asked of those it chose, and of no other.
        assert_eq!(read(posts().of(last().limit(1), 1)).await?, [112]);
        assert_eq!(read(posts().of(Author::latest_post, 1)).await?, [112]);
        let first = posts().of(last().limit(1), 1).filter(Post::id.eq(110));
        assert_eq!(read(first).await?, [0; 0]);
        // The deleted one is none of them, whatever the select reads.
        assert_eq!(read(every().of(last().limit(1), 1)).await?, [112]);

        // By the key the row holds, and with what is read beside each.
        let author = Repo::<Author>::scoped(Read)
            .of(Post::author, 110)
            .one()
            .await?;
        assert_eq!(author.map(|author| author.id), Some(1));
        let read = posts()
            .of(Author::posts, 1)
            .with(Post::comments)
            .with(Post::author);
        let read = read.find_by_id(110).await?.expect("hers");
        assert_eq!((read.1.len(), read.2.map(|by| by.id)), (1, Some(1)));
        Ok(())
    });
    kept.await.expect("what stands");
}

/// The key is asked whole: one column of a vote, and another of the next, are no vote.
#[tokio::test]
async fn a_row_keyed_by_two_columns_is_the_parent_of_its_own_rows_alone() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("INSERT INTO vote (post_id, author_id) VALUES (100, 1), (110, 2), (110, 3)")
        .await;
    let kept = unit(lab.pool(), For::Job, async {
        for ((post, author), expected) in [
            ((100, 1), Some(100)),
            ((110, 3), Some(110)),
            ((100, 3), None),
            ((110, 1), None),
        ] {
            let of = Repo::<Post>::unscoped().of(Vote::post, (post, author));
            assert_eq!(
                of.one().await?.map(|post| post.id),
                expected,
                "{post} {author}"
            );
        }
        // Nor is the vote chosen every one on that post.
        let last = Post::votes.order_by(Vote::author_id.desc()).limit(1);
        let last = Repo::<Vote>::unscoped().of(last, 110).all().await?;
        assert_eq!(
            last.iter().map(|vote| vote.author_id).collect::<Vec<_>>(),
            [3]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// The keys of the rows of `E` meeting each of `conditions` that the caller `of` says reads.
async fn meeting<E: Entity, const N: usize>(
    lab: &Lab,
    of: impl Fn() -> For,
    conditions: [Condition<E>; N],
    key: impl Fn(&E) -> i64,
) -> [Vec<i64>; N] {
    let mut met = [const { Vec::new() }; N];
    for (condition, met) in conditions.into_iter().zip(&mut met) {
        let read = unit(
            lab.pool(),
            of(),
            Repo::<E>::scoped(Read).filter(condition).all(),
        );
        met.extend(read.await.expect("rows").iter().map(&key));
        met.sort_unstable();
    }
    met
}

/// `zoe` has no post, and `yan` one deleted and one of another org: to one of org 1, neither has
/// any. `ada` has two, the last of which is not the one published.
pub(crate) const MORE_AUTHORS: &str = "\
    INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe'), (7, 1, 'yan');
    INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at, deleted_at) VALUES
        (112, 1, 1, 'p112', 'Post 112', now(), now(), NULL),
        (113, 1, 1, 'p113', 'Post 113', now(), now(), now()),
        (170, 1, 7, 'p170', 'Post 170', now(), now(), now()),
        (270, 2, 7, 'p270', 'Post 270', now(), now(), NULL),
        (280, 2, 1, 'p280', 'Post 280', now(), now(), NULL);
    UPDATE post SET status = 'published' WHERE id IN (110, 170, 270, 280)";

#[tokio::test]
async fn rows_are_kept_by_what_points_to_them() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let first = || Author::posts.order_by(Post::id.asc());
    let id = |id: i64| Post::id.eq(id);
    let asked = [
        (Author::posts.exists(), &[1, 5][..]),
        (!Author::posts.exists(), &[6, 7]),
        (Author::posts.has(id(110)), &[1]),
        (!Author::posts.has(id(110)), &[5, 6, 7]),
        // One of an org its caller does not read, and one deleted.
        (Author::posts.has(id(280) | id(170)), &[]),
        (Author::published_posts.exists(), &[1]),
        (Author::published_posts.has(id(112)), &[]),
        (Author::posts.filter(id(112)).has(id(110)), &[]),
        // The latest she may read is asked, and none before it.
        (Author::latest_post.has(id(112)), &[1]),
        (Author::latest_post.has(id(110)), &[]),
        (!Author::latest_post.has(id(110)), &[1, 5, 6, 7]),
        (Author::latest_post.filter(id(110)).has(id(110)), &[1]),
        (Author::latest_post.exists(), &[1, 5]),
        (first().limit(1).has(id(110)), &[1]),
        (first().limit(1).has(id(112)), &[]),
        (first().limit(1).offset(1).has(id(112)), &[1]),
        (Author::posts.offset(1).exists(), &[1]),
        (Author::posts.limit(5).exists(), &[1, 5]),
        (Author::posts.limit(0).exists(), &[]),
        // Of a relation of a relation, by either end.
        (
            Author::posts.has(Post::comments.has(Comment::id.eq(1500))),
            &[5],
        ),
        (
            Author::posts.has(Post::author.has(Author::latest_post.has(id(112)))),
            &[1],
        ),
    ];
    for (place, (condition, expected)) in asked.into_iter().enumerate() {
        let [met] = meeting(&lab, || of_all(1), [condition], |author: &Author| author.id).await;
        assert_eq!(met, expected, "case {place}");
    }
}

/// One who reads all of `org`.
pub(crate) fn of_all(org: i64) -> For {
    For::Caller(ability(|rules| {
        rules.tenant(org).can(Read, (Author, Post, Comment));
    }))
}

/// Two entities read the accounts, and what points to them goes by the key of the one or of the
/// other: what one calls the id of an account is another's.
#[tokio::test]
async fn what_points_to_a_row_goes_by_the_column_it_points_to() {
    let mut lab = Lab::new().await;
    lab.execute(ACCOUNTS).await;
    let of = || {
        For::Caller(ability(|rules| {
            rules.can(Read, (Account, ExternalAccount, Session, Badge));
        }))
    };
    let by_id = [
        Account::sessions.has(Session::id.eq(10)),
        Account::badges.has(Badge::id.eq(11)),
        Account::badges.exists(),
    ];
    let met = meeting(&lab, of, by_id, |account: &Account| account.id).await;
    assert_eq!(met, [vec![1], vec![1], vec![1, 2]]);
    let external = [ExternalAccount::badges.has(Badge::id.eq(11))];
    let met = meeting(&lab, of, external, |it: &ExternalAccount| it.external_id).await;
    assert_eq!(met, [vec![2]]);
}

/// A policy says what it opens by the live rows that point there, and what it bars by the deleted
/// ones too, whosever they are: each policy asks its own.
#[tokio::test]
async fn a_rule_reads_what_points_to_a_row_whosever_it_is() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let by = |id: i64| Author::posts.has(Post::id.eq(id));
    let opens = |condition: Condition<Author>| {
        ability(move |rules| {
            rules.tenant(1).can(Read, Author).when(condition);
        })
    };
    let bars = |condition: Condition<Author>| {
        ability(move |rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.cannot(Read, Author).when(condition);
        })
    };
    // 280 is of org 2, 113 and 170 are deleted, and their reader reads no post.
    let policies = [
        (vec![opens(by(280))], &[1][..]),
        (vec![opens(by(113))], &[]),
        (vec![opens(!by(113))], &[5, 6, 7]),
        (vec![opens(Author::latest_post.has(Post::id.eq(280)))], &[1]),
        (vec![bars(by(280))], &[5, 6, 7]),
        (vec![bars(by(113) | by(170))], &[5, 6]),
        (
            vec![opens(by(110) | by(150)), bars(by(170) | by(113))],
            &[5],
        ),
    ];
    for (place, (policies, expected)) in policies.into_iter().enumerate() {
        let read = async {
            let rows = Repo::<Author>::scoped(Read).order_by(Author::id.asc());
            let rows = rows.all().await?;
            Ok::<Vec<i64>, RepoError>(rows.iter().map(|author| author.id).collect())
        };
        let mut policies = policies.into_iter();
        let first = policies.next().expect("a policy");
        let met = match policies.next() {
            None => unit(lab.pool(), For::Caller(first), read).await,
            Some(other) => {
                let both = with_ability(other.into(), read);
                unit(lab.pool(), For::Caller(first), both).await
            }
        };
        assert_eq!(met.expect("rows"), expected, "case {place}");
    }
}

/// A rule on the posts asks of their authors what it says, whichever of them its caller reads: here
/// `mal` alone, by a rule that names the posts back in the second.
#[tokio::test]
async fn a_rule_of_a_related_row_is_the_policys_too() {
    let lab = Lab::holding(BLOG).await;
    for his in [Author::id.eq(5), Author::posts.has(Post::id.eq(150))] {
        let caller = For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Comment);
            let theirs = Post::author.has(Author::org_id.eq(1));
            org.can(Read, Post).when(theirs);
            org.can(Read, Author).when(his);
        }));
        let read = unit(lab.pool(), caller, async {
            let comments = || Repo::<Comment>::scoped(Read).order_by(Comment::id.asc());
            let asked = comments().filter(Comment::post.exists()).all().await?;
            Ok((asked, comments().with(Comment::post).all().await?))
        });
        let (asked, joined) = read.await.expect("rows");
        let asked: Vec<i64> = asked.iter().map(|comment| comment.id).collect();
        let joined = joined.iter();
        let joined = joined.filter_map(|(it, post)| Some((it.id, post.as_ref()?.id)));
        assert_eq!(asked, [1100, 1500]);
        assert_eq!(joined.collect::<Vec<_>>(), [(1100, 110), (1500, 150)]);
    }
}

/// `replies` and `latest_reply` reach their own entity, whose rows stand twice in the statement.
#[tokio::test]
async fn a_relation_to_its_own_entity_answers_as_sql_by_hand() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, body, deleted_at) VALUES
             (1, 1, 110, NULL, 'first', NULL), (2, 1, 110, 1, 'yes', NULL),
             (3, 1, 110, 1, 'no', NULL), (4, 1, 110, 1, 'gone', now()),
             (5, 2, 110, 1, 'elsewhere', NULL), (6, 1, 110, 2, 'no', NULL)",
    )
    .await;
    let said = |body: &str| Comment::body.eq(body);
    let conditions = [
        Comment::replies.exists(),
        Comment::replies.has(said("yes")),
        Comment::latest_reply.has(said("no")),
        Comment::latest_reply.has(said("yes")),
        Comment::replies.has(Comment::replies.exists()),
        Comment::replied.has(Comment::replied.exists()),
    ];
    let met = meeting(
        &lab,
        || of_all(1),
        conditions,
        |comment: &Comment| comment.id,
    )
    .await;
    assert_eq!(
        met,
        [vec![1, 2], vec![1], vec![1, 2], vec![], vec![1], vec![6]]
    );
}

async fn named(code: &str) -> Result<Customer, RepoError> {
    let customer = NewCustomer {
        country_code: Some(code.into()),
    };
    Repo::insert(customer).await
}

fn ids_of(customers: &[Customer]) -> Vec<i64> {
    customers.iter().map(|customer| customer.id).collect()
}

/// Its caller branches on the class, and an operator reads the server's own code, never its words,
/// which quote the row.
#[tokio::test]
async fn what_the_server_refuses_is_answered_by_its_class() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE FUNCTION refused(code text) RETURNS boolean LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'zzqx' USING ERRCODE = code, DETAIL = 'zzqx'; END $$",
    )
    .await;
    for (code, class) in [
        ("23505", "a unique key"),
        ("23503", "a foreign key"),
        ("40001", "a conflict"),
        ("40P01", "a conflict"),
        ("57014", "given up on"),
        ("23514", "a value"),
        ("22003", "a value"),
        ("42501", "any other"),
    ] {
        let read = Repo::<Post>::scoped(Read).filter(condition!("refused({code})"));
        let read = unit(lab.pool(), of(1), read.all()).await;
        let Err(Failed::Repo(met)) = read else {
            panic!("{code} is refused");
        };
        let (named, said) = match &met {
            RepoError::UniqueViolation(said) => ("a unique key", said.sqlstate()),
            RepoError::ForeignKeyViolation(said) => ("a foreign key", said.sqlstate()),
            RepoError::SerializationFailure(said) => ("a conflict", said.sqlstate()),
            RepoError::QueryCanceled(said) => ("given up on", said.sqlstate()),
            RepoError::Rejected(said) => ("a value", said.sqlstate()),
            _ => ("any other", code),
        };
        assert_eq!((named, said), (class, code));
        let printed = printed(&met);
        assert!(
            printed.contains(code) && !printed.contains("zzqx"),
            "{printed}"
        );
    }
}

/// The table of the posts, by a key it does not hold unique.
#[entity(table = "post")]
struct Shelf {
    #[column(key)]
    org_id: i64,
    title: String,
}

#[tokio::test]
async fn one_row_is_the_first_and_a_key_several_rows_hold_finds_none() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of(2), async {
        let last = Repo::scoped(Read).order_by(Post::id.desc());
        let last = last.one().await?.map(|post| post.id);
        let none = Repo::<Post>::scoped(Read).limit(0).one().await?;
        Ok((last, none.is_none()))
    })
    .await;
    assert_eq!(read.expect("answers"), (Some(250), true));

    let found = unit(
        lab.pool(),
        For::Job,
        Repo::<Shelf>::unscoped().find_by_id(2),
    )
    .await;
    let Err(Failed::Repo(refused)) = found else {
        let one = found.map(|shelf| shelf.map(|shelf| (shelf.org_id, shelf.title)));
        panic!("one of them: {one:?}");
    };
    let said = "several rows of `Shelf` hold the key it is found by";
    assert_eq!(refused.to_string(), said);
}

/// It runs once its unit ended, and still as the caller of that unit.
#[tokio::test]
async fn what_a_commit_held_reads_the_rows_of_who_held_it() {
    let lab = Lab::holding(BLOG).await;
    let (answer, answered) = oneshot::channel();
    let kept = unit(lab.pool(), of(2), async {
        let held = async {
            let _heard = answer.send(Repo::<Post>::all().await);
        };
        after_commit(held).await;
        Ok(())
    });
    kept.await.expect("nothing failed in it");
    let read = answered.await.expect("it ran").expect("rows");
    assert_eq!(read.len(), 6);
    assert!(read.iter().all(|post| post.org_id == 2));
}

/// Comments on two posts of org 1, one of them answered twice, and one on a post of org 1 by org 2.
const COMMENTS: &str = "\
    DELETE FROM comment; \
    INSERT INTO comment (id, org_id, post_id, reply_to, body) VALUES \
        (1, 1, 110, NULL, 'first'), (2, 1, 110, 1, 'yes'), (3, 1, 110, 1, 'no'), \
        (4, 1, 150, NULL, 'last'), (5, 2, 110, NULL, 'elsewhere')";

fn bodies(comments: &[Comment]) -> Vec<&str> {
    comments.iter().map(|comment| &*comment.body).collect()
}

/// The same rows as whole, in the same order and the same pages, each as what is chosen of it.
#[tokio::test]
async fn a_select_answers_the_values_it_chooses() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(COMMENTS).await;
    let kept = unit(lab.pool(), of_all(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.desc());
        let eight = (
            Post::title,
            Post::id,
            Post::org_id,
            Post::author_id,
            Post::status,
            Post::created_at,
            Post::deleted_at,
            expression!("upper({Post::slug})" as String),
        );
        let chosen = posts().select(eight).all().await?;
        let whole = posts().all().await?.into_iter().map(|post| {
            (
                post.title,
                post.id,
                post.org_id,
                post.author_id,
                post.status,
                post.created_at,
                post.deleted_at,
                post.slug.to_uppercase(),
            )
        });
        assert_eq!(chosen, whole.collect::<Vec<_>>());

        // Neither the order nor the filter goes by what is chosen.
        let page: Vec<String> = posts()
            .select(Post::title)
            .filter(Post::author_id.is_not_null())
            .limit(2)
            .offset(1)
            .all()
            .await?;
        assert_eq!(page, ["Post 140", "Post 130"]);
        let status = expression!("coalesce({Post::status}, 'published')" as PostStatus);
        let found: Option<(PostStatus, String)> =
            posts().select((status, Post::slug)).find_by_id(110).await?;
        assert_eq!(found, Some((PostStatus::Draft, "p110".to_owned())));
        assert_eq!(posts().select(Post::id).find_by_id(210).await?, None);
        Ok(())
    });
    kept.await.expect("what stands");
}

/// What a relation goes by is read though it is not chosen, and answered to nobody.
#[tokio::test]
async fn a_relation_is_read_beside_chosen_values_as_beside_a_row() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(COMMENTS).await;
    let kept = unit(lab.pool(), of_all(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.asc());
        let named = |author: &Option<Author>| author.as_ref().map(|author| author.name.clone());
        let listed = posts().select((Post::id, Post::title)).with(Post::author);
        let listed: Vec<(i64, String, Option<Author>)> = listed.all().await?;
        let listed: Vec<_> = listed
            .iter()
            .map(|(id, title, author)| (*id, &**title, named(author)))
            .collect();
        let (ada, mal) = (Some("ada".to_owned()), Some("mal".to_owned()));
        assert_eq!(
            listed,
            [
                (100, "Post 100", None),
                (110, "Post 110", ada.clone()),
                (120, "Post 120", None),
                (130, "Post 130", None),
                (140, "Post 140", None),
                (150, "Post 150", mal.clone()),
            ]
        );

        // Two lists, one of lists, around a joined row that has a list of its own, and a value last.
        let comments = Post::comments.order_by(Comment::id.asc());
        let answered = comments.with(Comment::replies.order_by(Comment::id.desc()));
        let long = expression!("length({Post::title})" as i32);
        let among = posts()
            .filter(Post::author_id.eq(1) | Post::author_id.eq(2) | Post::author_id.eq(5))
            .select(Post::slug)
            .with(answered)
            .with(Post::author.with(Author::posts))
            .with(Post::comments.filter(Comment::reply_to.is_null()))
            .with(long);
        let mut said = Vec::new();
        for (slug, comments, author, first, long) in among.all().await? {
            let comments: Vec<_> = comments
                .into_iter()
                .map(|(comment, replies)| format!("{} {:?}", comment.body, bodies(&replies)))
                .collect();
            let author = author.map(|(author, posts)| (author.name, posts_of(&posts)));
            said.push((
                slug,
                comments.join(", "),
                author,
                bodies(&first).join(", "),
                long,
            ));
        }
        assert_eq!(
            said,
            [
                (
                    "p110".to_owned(),
                    r#"first ["no", "yes"], yes [], no []"#.to_owned(),
                    Some(("ada".to_owned(), vec![110])),
                    "first".to_owned(),
                    8,
                ),
                ("p120".to_owned(), String::new(), None, String::new(), 8),
                (
                    "p150".to_owned(),
                    "last []".to_owned(),
                    Some(("mal".to_owned(), vec![150])),
                    "last".to_owned(),
                    8,
                ),
            ]
        );
        Ok(())
    });
    kept.await.expect("what stands");
}

/// Six posts of org 1 are live, as many of org 2, and the rows of a list are those of one parent,
/// whichever others are read with it.
#[tokio::test]
async fn a_value_beside_a_row_is_of_the_rows_within_reach() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let kept = unit(lab.pool(), of_all(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.desc());
        let place = || expression!("row_number() OVER (ORDER BY {Post::id})" as i64);
        let of = || expression!("count(*) OVER ()" as i64);
        let ranked: Vec<(Post, i64, i64)> = posts().with(place()).with(of()).all().await?;
        let ranked = ranked
            .iter()
            .map(|(post, place, of)| (post.id, *place, *of));
        let ranked: Vec<_> = ranked.collect();
        let live = posts().all().await?.len();
        let count = i64::try_from(live).expect("a few");
        assert_eq!(ranked.len(), live);
        assert_eq!(ranked[0].1, count);
        assert!(ranked.iter().all(|(_, _, of)| *of == count), "{ranked:?}");
        // Before the bound, as an order is.
        let first = posts().with(place()).limit(1).all().await?;
        assert_eq!(first[0].1, count);

        let authors = || Repo::<Author>::scoped(Read).order_by(Author::id.asc());
        let own = || {
            Author::posts
                .order_by(Post::id.asc())
                .with(place())
                .with(of())
        };
        type Placed = Vec<(Post, i64, i64)>;
        let read = |authors: Vec<(Author, Placed)>| -> Vec<(i64, Vec<_>)> {
            let of = |(author, posts): (Author, Placed)| {
                let posts = posts.iter().map(|(post, place, of)| (post.id, *place, *of));
                (author.id, posts.collect())
            };
            authors.into_iter().map(of).collect()
        };
        let every = read(authors().with(own()).all().await?);
        assert_eq!(every[0], (1, vec![(110, 1, 2), (112, 2, 2)]));
        let mal = || Author::id.eq(5);
        let alone = read(authors().filter(mal()).with(own()).all().await?);
        let among = every.iter().find(|(id, _)| *id == 5);
        assert_eq!(alone.first(), among);
        // Of the one row a relation reaches, which several rows of the select may share.
        let shared = posts().filter(Post::author_id.eq(1));
        let one = expression!("count(*) OVER ()" as i64);
        let shared = shared.with(Post::author.with(one)).all().await?;
        let counted = shared
            .iter()
            .map(|(_, author)| author.as_ref().map(|it| it.1));
        assert_eq!(counted.collect::<Vec<_>>(), [Some(1), Some(1)]);
        Ok(())
    });
    kept.await.expect("what stands");
}

/// What a value's SQL calls may write: a connection of no transaction would keep it whatever comes
/// after it.
#[tokio::test]
async fn a_value_beside_a_row_that_may_write_is_read_in_a_transaction() {
    let lab = Lab::holding(BLOG).await;
    let logs = LogCapture::install();
    let half = || expression!("{Post::id} / 2" as i64);
    let read = async |select: Pin<Box<dyn Future<Output = Result<usize, RepoError>> + Send>>| {
        let past = logs.find(ORM, "statement").len();
        let read = unit_under(TransactionPolicy::Pool, lab.pool(), of(1), select);
        read.await.expect("rows");
        logs.find(ORM, "statement")[past].field("text")
    };
    let begun = Some("BEGIN".to_owned());
    let posts = || Repo::<Post>::scoped(Read);
    let own = async move { Ok(posts().with(half()).all().await?.len()) };
    assert_eq!(read(Box::pin(own)).await, begun);
    let listed = Repo::<Author>::scoped(Read).with(Author::posts.with(half()));
    let listed = async move { Ok(listed.all().await?.len()) };
    assert_eq!(read(Box::pin(listed)).await, begun);
    let plain = async move { Ok(posts().with(Post::id + 1).all().await?.len()) };
    assert_ne!(read(Box::pin(plain)).await, begun);
}

/// A `coalesce` is of any row, and the author of 100, of 120 and of 130 is none.
#[tokio::test]
async fn an_absent_row_is_told_by_its_own_columns() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of_all(1), async {
        let named = || expression!("coalesce({Author::name}, 'nobody')" as String);
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.asc()).limit(4);
        let whole = posts().with(Post::author.with(named())).all().await?;
        let read = |author: Option<(Author, String)>| author.map(|(it, said)| (it.name, said));
        let whole = whole
            .into_iter()
            .map(|(post, author)| (post.id, read(author)));
        let ada = Some(("ada".to_owned(), "ada".to_owned()));
        let expected = [(100, None), (110, ada), (120, None), (130, None)];
        assert_eq!(whole.collect::<Vec<_>>(), expected);
        // In lower case it is null where the row is absent, and joined with it.
        let lower = Author::name.ignore_case();
        let chosen = posts().select(Post::id).with(Post::author.with(lower));
        let chosen = chosen.all().await?.into_iter();
        let chosen = chosen.map(|(id, author)| (id, read(author)));
        assert_eq!(chosen.collect::<Vec<_>>(), expected);
        Ok(())
    });
    kept.await.expect("what stands");
}

#[column_enum(type = "mood")]
enum Mood {
    Calm,
}

/// What `said` answers of the post 110, or why it is refused, its whole chain.
async fn computed<V: Send + 'static>(
    lab: &Lab,
    said: impl nest_rs_database::__private::Selectable<Post, Value = V> + Send,
) -> String {
    let read = Repo::<Post>::unscoped()
        .filter(Post::id.eq(110))
        .select(said);
    match unit(lab.pool(), For::Job, read.all()).await {
        Err(Failed::Repo(met)) => printed(&met),
        other => panic!("it is refused: {:?}", other.map(|rows| rows.len())),
    }
}

#[tokio::test]
async fn a_computed_value_of_another_type_is_refused_and_never_said() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("CREATE TYPE mood AS ENUM ('calm')").await;
    let refused = [
        computed(&lab, expression!("{Post::id} * 71077" as i32)).await,
        computed(&lab, expression!("nullif({Post::id}, 110)" as i64)).await,
        computed(
            &lab,
            (Post::id, expression!("71077 + {Post::id}" as String)),
        )
        .await,
        computed(
            &lab,
            (Post::id, expression!("'x71077' || {Post::slug}" as Mood)),
        )
        .await,
        // Whatever stands after it.
        computed(
            &lab,
            (
                Post::id,
                expression!("'x71077' || {Post::slug}" as Mood),
                Post::title,
                Post::slug,
            ),
        )
        .await,
        computed(
            &lab,
            (
                Post::id,
                Post::title,
                expression!("nullif({Post::id}, 110)" as i64),
                Post::slug,
            ),
        )
        .await,
    ];
    let said = [
        "what the statement computes holds int8",
        "what the statement computes holds null",
        "what the statement computes holds int8",
        "what the statement computes holds another type",
        "what the statement computes holds another type",
        "what the statement computes holds null",
    ];
    for (refused, said) in refused.iter().zip(said) {
        assert!(refused.contains(said), "{refused}");
        assert!(!refused.contains("71077"), "{refused}");
    }
    // Nor is what is computed blamed for a column after it.
    lab.execute("ALTER TABLE post ALTER title DROP NOT NULL; UPDATE post SET title = NULL")
        .await;
    let length = expression!("length({Post::slug})" as i32);
    let refused = computed(&lab, (Post::id, length, Post::title, Post::slug)).await;
    assert!(
        refused.contains("title` reads text, and its column holds null"),
        "{refused}"
    );
}

/// 230 is of org 2, and 130 by an author its reader does not read.
#[tokio::test]
async fn a_row_out_of_reach_fails_no_value_beside_one() {
    let lab = Lab::holding(BLOG).await;
    let by_ada = || {
        For::Caller(ability(|rules| {
            rules.can(Read, Author);
            let own = Post::author.has(Author::org_id.eq(1));
            rules.can(Read, Post).when(own);
        }))
    };
    let read = async |of: For, row: i64| {
        let share = expression!("100 / ({Post::id} - {row})" as i64);
        let posts = Repo::<Post>::scoped(Read).select((Post::id, share));
        unit(lab.pool(), of, posts.all()).await
    };
    assert_eq!(read(of(1), 230).await.expect("rows").len(), 6);
    assert_eq!(read(by_ada(), 130).await.expect("rows").len(), 4);
    let own = read(of(1), 130).await.expect_err("their own row fails");
    assert!(matches!(own, Failed::Repo(RepoError::Rejected(_))));
}

/// Each way of saying that `$held` is one of `$values` or none, `$other` beside it in the last two.
macro_rules! ways {
    ($held:expr, $other:expr, $values:expr) => {
        [
            $held.is_in($values),
            $held.not_in($values),
            !$held.is_in($values),
            !$held.not_in($values),
            !($other | $held.is_in($values)),
            !($other & $held.not_in($values)),
        ]
    };
}

/// That `asked` keeps the rows `listed` does, read and held.
async fn alike<E: Writable>(
    said: &str,
    key: Column<E, Kept<i64>>,
    asked: Condition<E>,
    listed: Condition<E>,
) -> Result<Vec<i64>, RepoError> {
    let rows = |condition| {
        let rows = Repo::<E>::scoped(Read).filter(condition);
        rows.order_by(key.asc()).select(key)
    };
    let text = rows(asked.clone()).statement()?.text().to_owned();
    let listed = rows(listed).all().await?;
    assert_eq!(
        rows(asked.clone()).all().await?,
        listed,
        "{said}, read: {text}"
    );
    let held = rows(asked).for_update().all().await?;
    assert_eq!(held, listed, "{said}, held");
    Ok(listed)
}

/// One who may read all of org 1, and hold its posts and its authors.
fn holder_of_all() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can((Read, Update), (Author, Post, Comment));
    }))
}

#[tokio::test]
async fn a_select_in_a_condition_says_what_the_list_of_its_answers_does() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "UPDATE comment SET pinned_by = CASE WHEN id % 3 = 0 THEN NULL ELSE 1 + id % 5 END",
    )
    .await;
    let read = unit(lab.pool(), holder_of_all(), async {
        let pinned = |by: Condition<Comment>| Repo::<Comment>::scoped(Read).filter(by);
        let few = || Comment::pinned_by.lt(3);
        let kinds = [
            (Comment::id.lt(0), (false, false)),
            (Comment::pinned_by.is_null(), (true, false)),
            (few(), (false, true)),
            (Comment::pinned_by.is_null() | few(), (true, true)),
        ];
        for (kind, (by, holds)) in kinds.into_iter().enumerate() {
            let select = || pinned(by.clone()).select(Comment::pinned_by);
            let answers = select().all().await?;
            let list = || answers.iter().copied().flatten();
            let met = (answers.contains(&None), list().next().is_some());
            assert_eq!(met, holds, "nulls, and values");
            let other = || Post::id.eq(110);
            let asked = ways!(Post::author_id, other(), select());
            let listed = ways!(Post::author_id, other(), list());
            for (way, (asked, listed)) in asked.into_iter().zip(listed).enumerate() {
                alike(&format!("{kind}, {way}"), Post::id, asked, listed).await?;
            }
            let other = || Author::id.eq(4);
            let asked = ways!(Author::id, other(), select());
            let listed = ways!(Author::id, other(), list());
            for (way, (asked, listed)) in asked.into_iter().zip(listed).enumerate() {
                let said = format!("{kind}, {way}, of a key");
                alike(&said, Author::id, asked, listed).await?;
            }
            // It is null, whatever its type says.
            let other = || Post::id.eq(110);
            let held = || expression!("nullif({Post::author_id}, 4)" as i64);
            let asked = ways!(held(), other(), select());
            let listed = ways!(held(), other(), list());
            for (way, (asked, listed)) in asked.into_iter().zip(listed).enumerate() {
                let said = format!("{kind}, {way}, of a text");
                alike(&said, Post::id, asked, listed).await?;
            }
        }
        Ok(())
    });
    read.await.expect("answers");
}

/// The values of `select`, its nulls left out.
async fn listed<E: Entity, T: Send + 'static>(
    select: RepoSelect<E, Option<T>>,
) -> Result<Vec<T>, RepoError> {
    Ok(select.all().await?.into_iter().flatten().collect())
}

#[tokio::test]
async fn a_select_in_a_condition_is_asked_with_all_it_says() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "UPDATE comment SET pinned_by = CASE WHEN id % 3 = 0 THEN NULL ELSE 1 + id % 5 END;
         UPDATE post SET title = (ARRAY['ada', 'Bob', 'MAL', 'eve'])[1 + id / 10 % 4]",
    )
    .await;
    let read = unit(lab.pool(), holder_of_all(), async {
        let comments = || Repo::<Comment>::scoped(Read);
        let some = |said: &str, kept: Vec<i64>| {
            assert!((1..6).contains(&kept.len()), "{said}: {kept:?}");
        };
        let groups = || {
            let groups = comments().group_by(Comment::pinned_by);
            groups.having(Comment::id.count().gt(1))
        };
        let list: Vec<i64> = groups().all().await?.into_iter().flatten().collect();
        let by = Post::author_id;
        some(
            "groups",
            alike("groups", Post::id, by.is_in(groups()), by.is_in(list)).await?,
        );
        let last = || {
            let last = comments().order_by(Comment::id.desc()).offset(1).limit(2);
            last.select(Comment::pinned_by)
        };
        let list = listed(last()).await?;
        some(
            "a page",
            alike("a page", Post::id, by.is_in(last()), by.is_in(list)).await?,
        );
        let hers = || {
            comments()
                .of(Post::comments, 110)
                .select(Comment::pinned_by)
        };
        let list = listed(hers()).await?;
        some(
            "of one",
            alike("of one", Post::id, by.not_in(hers()), by.not_in(list)).await?,
        );
        // A select in a select.
        let said = || {
            let of_mal = Repo::<Author>::scoped(Read).filter(Author::name.eq("mal"));
            let posts = Repo::<Post>::scoped(Read);
            let posts = posts.filter(by.is_in(of_mal.select(Author::id)));
            comments().filter(Comment::post_id.is_in(posts.select(Post::id)))
        };
        let list = said().select(Comment::post_id).all().await?;
        let posts = said().select(Comment::post_id);
        assert_eq!(
            alike(
                "of a select",
                Post::id,
                Post::id.is_in(posts),
                Post::id.is_in(list)
            )
            .await?,
            [150]
        );
        // In lower case where either side says so.
        let names = || Repo::<Author>::scoped(Read).select(Author::name);
        let list = || async { names().all().await };
        let title = Post::title;
        let as_they_are = alike(
            "a text",
            Post::id,
            title.is_in(names()),
            title.is_in(list().await?),
        );
        let as_they_are = as_they_are.await?;
        let lowered = || title.ignore_case().is_in(names());
        let of_a_list = || async { Ok::<_, RepoError>(title.ignore_case().is_in(list().await?)) };
        let either = alike("the column's case", Post::id, lowered(), of_a_list().await?).await?;
        let names = Repo::<Author>::scoped(Read).select(Author::name.ignore_case());
        let of_the_select = title.is_in(names);
        let other = alike("its case", Post::id, of_the_select, of_a_list().await?).await?;
        assert!(
            as_they_are.len() < either.len(),
            "{as_they_are:?} {either:?}"
        );
        assert_eq!(other, either);
        Ok(())
    });
    read.await.expect("answers");
}

#[tokio::test]
async fn a_relation_asks_a_select_of_the_rows_it_reaches() {
    let lab = Lab::holding(BLOG).await;
    let read = unit(lab.pool(), of_all(1), async {
        let commented = || {
            let few = Repo::<Comment>::scoped(Read).filter(Comment::id.lt(1300));
            few.select(Comment::post_id)
        };
        let authors = || Repo::<Author>::scoped(Read).order_by(Author::id.asc());
        let by_list = Author::posts.filter(Post::id.is_in(commented().all().await?));
        let asked = || Author::posts.filter(Post::id.is_in(commented()));
        let told = |rows: Vec<(Author, Vec<Post>)>| -> Vec<(i64, Vec<i64>)> {
            let rows = rows.into_iter();
            rows.map(|(author, posts)| (author.id, posts_of(&posts)))
                .collect()
        };
        let expected = told(authors().with(by_list).all().await?);
        assert_eq!(expected, [(1, vec![110]), (5, vec![])]);
        assert_eq!(told(authors().with(asked()).all().await?), expected);
        let after = Repo::<Author>::load(authors().all().await?, asked());
        assert_eq!(told(after.await?), expected);
        let has = authors().filter(asked().exists()).select(Author::id);
        assert_eq!(has.all().await?, [1]);
        Ok(())
    });
    read.await.expect("answers");
}

/// A table whose columns bear the words a statement might call by what it puts beside a row.
#[expect(dead_code, reason = "a column is asked of, or named by hand")]
#[entity]
struct Entry {
    id: i64,
    v: i64,
    #[column(unique)]
    key: i64,
    place: i64,
    since: i64,
    kept: i64,
}

const ENTRIES: &str = "
CREATE TABLE entry (id bigint GENERATED BY DEFAULT AS IDENTITY (START 10) PRIMARY KEY,
    v bigint NOT NULL, key bigint NOT NULL UNIQUE, place bigint NOT NULL, since bigint NOT NULL,
    kept bigint NOT NULL);
INSERT INTO entry SELECT id, id, id, id, id, id FROM generate_series(1, 3) AS id";

fn entry(key: i64) -> NewEntry {
    NewEntry {
        v: key,
        key,
        place: key,
        since: key,
        kept: key,
    }
}

/// Who does all to the entries, by a rule that names each of their columns.
fn every_entry() -> For {
    For::Caller(ability(|rules| {
        let every = condition!("id + v + key + place + since + kept > 0");
        rules.can(Manage, Entry).when(every);
    }))
}

fn by_hand() -> Expression<Entry, i64> {
    expression!("v + 0" as i64)
}

/// Written with no slot, a column is the app's, whatever a statement puts beside its row.
#[tokio::test]
async fn a_column_named_by_hand_is_the_apps() {
    let mut lab = Lab::new().await;
    lab.execute(ENTRIES).await;
    let found = unit(lab.pool(), every_entry(), async {
        let of_first = || Repo::<Entry>::scoped(Read).filter(Entry::id.eq(1));
        let first = || of_first().select(Entry::v);
        let of = |asked| Repo::<Entry>::scoped(Read).filter(asked).select(Entry::id);
        Ok([
            of(by_hand().is_in(first())).all().await?,
            of(by_hand().is_in(first())).for_update().all().await?,
            of(by_hand().not_in(first())).all().await?,
            of(!by_hand().is_in(first())).for_update().all().await?,
            of(by_hand().eq(of_first().aggregate(Entry::v.max())))
                .all()
                .await?,
        ])
    });
    let expected = [vec![1], vec![1], vec![2, 3], vec![2, 3], vec![1]];
    assert_eq!(found.await.expect("answers"), expected);
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE post SET title = 'ada' WHERE id = 110")
        .await;
    let held = unit(lab.pool(), For::Job, async {
        let titled = Author::posts.filter(condition!("title = 'ada' AND id > 100"));
        let of = || Repo::<Post>::unscoped().of(titled.clone().limit(5), 1);
        Ok((
            of().all().await?.len(),
            of().for_update().all().await?.len(),
        ))
    });
    assert_eq!(held.await.expect("answers"), (1, 1));
}

/// Nor is one of what a write reads its rows from, or finds them by.
#[tokio::test]
async fn a_column_a_write_names_by_hand_is_the_apps() {
    let mut lab = Lab::new().await;
    lab.execute(ENTRIES).await;
    let written = unit(lab.pool(), every_entry(), async {
        let of_first = Repo::<Entry>::scoped(Read).filter(Entry::id.eq(1));
        let more = || -> Expression<Entry, i64> { expression!("v + key + id - place" as i64) };
        assert_eq!(Repo::<Entry>::update(2).set(Entry::v, more()).await?.v, 4);
        let last = Repo::<Entry>::update_many(by_hand().gt(0)).set(Entry::v, more());
        assert_eq!(last.order_by(Entry::id.desc()).limit(1).await?, 1);
        let new = Repo::<Entry>::insert_many([entry(20), entry(21)]).await?;
        assert_eq!(new.len(), 2);
        let met = Repo::<Entry>::insert_many([entry(20), entry(22)]);
        assert_eq!(met.or_existing(Entry::key).await?.len(), 2);
        Repo::<Entry>::delete_many(by_hand().is_in(of_first.select(Entry::v))).await
    });
    assert_eq!(written.await.expect("writes"), 1);
}
