//! Covers `src/repo_load.rs`: a relation read into rows already held answers what `with` does.

use nest_rs_authz::Read;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{BelongsTo, Decimal, HasMany, HasOne, Timestamp, Value};
use nest_rs_database::TransactionPolicy;
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::{column_enum, condition, entity, expression};
use nest_rs_testing::LogCapture;

use crate::BLOG;
use crate::blog::{Author, Comment, Failed, For, Post, ability, unit, unit_under};
use crate::lab::Lab;
use crate::repo_select::{MORE_AUTHORS, of, of_all, posts_of, reads};

fn author(id: i64) -> Author {
    Author {
        id,
        org_id: 1,
        name: "held".to_owned(),
        banned: false,
        deleted_at: None,
    }
}

#[tokio::test]
async fn a_parent_given_twice_is_answered_whole_each_time() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let logs = LogCapture::install();
    let kept = unit(lab.pool(), of_all(1), async {
        let given = [5, 1, 6, 1].map(author).to_vec();
        let posts = Author::posts.order_by(Post::id.desc());
        let read = Repo::<Author>::load(given, posts.with(Post::comments)).await?;
        let read: Vec<_> = read
            .iter()
            .map(|(author, posts)| {
                let of = |(post, said): &(Post, Vec<Comment>)| {
                    (post.id, said.iter().map(|it| it.id).collect::<Vec<_>>())
                };
                (author.id, posts.iter().map(of).collect::<Vec<_>>())
            })
            .collect();
        let ada = || (1, vec![(112, vec![]), (110, vec![1100])]);
        assert_eq!(
            read,
            [(5, vec![(150, vec![1500])]), ada(), (6, vec![]), ada()]
        );
        assert_eq!(reads(&logs), 2);
        Ok(())
    });
    kept.await.expect("what stands");
}

#[tokio::test]
async fn a_relation_loaded_is_the_one_read_with_the_rows() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(MORE_AUTHORS).await;
    let logs = LogCapture::install();
    let kept = unit(lab.pool(), of_all(1), async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.asc());
        let names = |posts: Vec<(Post, Option<Author>)>| -> Vec<(i64, Option<String>)> {
            let name = |(post, by): (Post, Option<Author>)| (post.id, by.map(|by| by.name));
            posts.into_iter().map(name).collect()
        };
        // One has no author, and those of three are deleted or of org 2.
        let loaded = Repo::<Post>::load(posts().all().await?, Post::author).await?;
        assert_eq!(
            names(loaded),
            names(posts().with(Post::author).all().await?)
        );

        let authors = || Repo::<Author>::scoped(Read).order_by(Author::id.asc());
        let last = || Author::posts.order_by(Post::id.desc()).limit(1);
        let with = authors().with(Author::latest_post).with(last()).all();
        // Beside what was loaded already.
        let first = Repo::<Author>::load(authors().all().await?, Author::latest_post);
        let loaded = Repo::<Author>::load(first.await?, last()).await?;
        let told = |rows: Vec<(Author, Option<Post>, Vec<Post>)>| -> Vec<_> {
            let of = |(author, latest, last): (Author, Option<Post>, Vec<Post>)| {
                (author.id, latest.map(|it| it.id), posts_of(&last))
            };
            rows.into_iter().map(of).collect()
        };
        let loaded = told(loaded);
        assert_eq!(loaded[0], (1, Some(112), vec![112]));
        assert_eq!(loaded, told(with.await?));

        let (ada, posts) = Repo::<Author>::load(author(1), Author::posts).await?;
        assert_eq!((ada.id, posts.len()), (1, 2));

        // One with no key, none at all, and what its caller reads nothing of.
        let before = reads(&logs);
        let mut lone = Repo::<Post>::unscoped()
            .filter(Post::id.eq(100))
            .all()
            .await?;
        let lone = lone.pop().expect("one by nobody");
        assert_eq!(
            Repo::<Post>::load(lone, Post::author)
                .await?
                .1
                .map(|by| by.id),
            None
        );
        assert!(
            Repo::<Author>::load(Vec::<Author>::new(), Author::posts)
                .await?
                .is_empty()
        );
        let sent = Repo::<Post>::load(Vec::<Post>::new(), Post::votes).statement()?;
        assert!(sent.is_none(), "{sent:?}");
        assert_eq!(reads(&logs) - before, 1);
        Ok(())
    });
    kept.await.expect("what stands");
    let voted = unit(lab.pool(), of(1), async {
        let post = Repo::<Post>::find_by_id(110).await?.expect("its own");
        let everyones = Repo::<Post>::unscoped().load(post, Post::comments).await?;
        let mute = Repo::<Post>::load(everyones, Post::comments);
        assert!(
            mute.statement()?.is_none(),
            "none of its rules reads a comment"
        );
        Ok(())
    });
    voted.await.expect("what stands");
    let job = unit(lab.pool(), For::Job, async {
        let theirs = Repo::<Author>::unscoped()
            .load(author(1), Author::posts)
            .await?;
        assert_eq!(theirs.1.len(), 4);
        Repo::<Author>::load(author(1), Author::posts)
            .await
            .map(drop)
    });
    let Err(Failed::Repo(RepoError::Other { .. })) = job.await else {
        panic!("a job works for no one");
    };
}

/// A key is sent once however many rows hold it, and however many there are they are one value.
#[tokio::test]
async fn parents_sharing_a_key_bind_it_once() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
         SELECT 1000 + n, 1, 1, 'm' || n, 'More', now(), now() FROM generate_series(1, 50) n",
    )
    .await;
    let kept = unit(lab.pool(), of(1), async {
        let more = || {
            Repo::<Post>::scoped(Read)
                .filter(Post::title.eq("More"))
                .all()
        };
        let sent = Repo::<Post>::load(more().await?, Post::author).statement()?;
        let sent = sent.expect("a key");
        let lists = sent.values().iter().filter_map(|value| match value {
            Value::List(_, keys) => Some(keys.len()),
            _ => None,
        });
        assert_eq!(lists.collect::<Vec<_>>(), [1]);
        let read = Repo::<Post>::load(more().await?, Post::author).await?;
        assert_eq!(read.len(), 50);
        let ada = |(_, by): &(Post, Option<Author>)| by.as_ref().is_some_and(|by| by.name == "ada");
        assert!(read.iter().all(ada));
        Ok(())
    });
    kept.await.expect("what stands");
}

#[tokio::test]
async fn a_hundred_thousand_parents_are_one_value() {
    let lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), of(1), async {
        let given: Vec<Author> = (1..=100_000).map(author).collect();
        let load = Repo::<Author>::load(given, Author::posts);
        let read = load.await?;
        assert_eq!(read.len(), 100_000);
        let posted = read.iter().filter(|(_, posts)| !posts.is_empty());
        let posted: Vec<_> = posted
            .map(|(author, posts)| (author.id, posts_of(posts)))
            .collect();
        // Those of `bob`, `eve` and `dan` are org 1's all the same.
        let own = |id| (id, vec![100 + 10 * id]);
        assert_eq!(posted, [1, 2, 3, 4, 5].map(own));
        Ok(())
    });
    kept.await.expect("what stands");
}

#[entity]
struct Shop {
    id: i64,
    code: String,
    #[relation(key = shop_code, to = code)]
    tills: HasMany<Till>,
}

#[entity]
struct Till {
    id: i64,
    shop_code: String,
    #[relation(key = shop_code, to = code)]
    shop: BelongsTo<Shop>,
}

/// No boot compared these two with their tables.
#[tokio::test]
async fn a_key_that_finds_several_rows_is_refused_and_none_is_picked() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE shop (id bigint PRIMARY KEY, code text NOT NULL);
         INSERT INTO shop VALUES (1, 'a'), (2, 'b'), (3, 'b')",
    )
    .await;
    let till = |shop_code: &str| Till {
        id: 1,
        shop_code: shop_code.to_owned(),
    };
    let (a, b) = (till("a"), till("b"));
    let load = |till: Till| {
        unit(lab.pool(), For::Job, async {
            let loaded = Repo::<Till>::unscoped().load(till, Till::shop);
            loaded
                .await
                .map(|(till, shop)| (till.id, shop.map(|shop| (shop.id, shop.code))))
        })
    };
    assert_eq!(load(a).await.expect("one"), (1, Some((1, "a".to_owned()))));
    let Err(Failed::Repo(met)) = load(b).await else {
        panic!("two of one code");
    };
    let said = nest_rs_core::error_message(&met);
    assert!(
        said.contains("several rows of `Shop` hold the key it is found by"),
        "{said}"
    );
}

/// The boot refuses the collation, and a field reads neither of the two types: what says so here is
/// all an entity of a module the app does not import has.
#[tokio::test]
async fn a_text_the_database_alone_finds_equal_is_refused_and_never_lost() {
    for (column, why) in [
        ("text COLLATE folded", "Rust does not"),
        ("citext", "holds citext"),
        ("char(4)", "holds char"),
    ] {
        let mut lab = Lab::new().await;
        lab.execute(&format!(
            "CREATE EXTENSION citext;
             CREATE COLLATION folded (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
             CREATE TABLE shop (id bigint PRIMARY KEY, code text NOT NULL);
             INSERT INTO shop VALUES (1, 'Ann'), (2, 'bob');
             CREATE TABLE till (id bigint PRIMARY KEY, shop_code {column} NOT NULL);
             INSERT INTO till VALUES (10, 'Ann'), (11, 'ann'), (12, 'bob')",
        ))
        .await;
        let read = unit(lab.pool(), For::Job, async {
            Repo::<Shop>::unscoped().with(Shop::tills).all().await
        });
        let Err(Failed::Repo(met)) = read.await else {
            panic!("a till of no shop in a {column}");
        };
        let said = nest_rs_core::error_message(&met);
        assert!(
            said.contains("`Till.shop_code`") && said.contains(why),
            "{said}"
        );
    }
}

/// A bound is taken key by key, and what it chose is of the key it was chosen for, whatever the row
/// holds: the database finds one till for both shops.
#[tokio::test]
async fn what_a_bound_chooses_is_of_the_key_it_was_chosen_for() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE COLLATION folded (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
         CREATE TABLE shop (id bigint PRIMARY KEY, code text NOT NULL);
         INSERT INTO shop VALUES (1, 'Ann'), (2, 'ann'), (3, 'bob');
         CREATE TABLE till (id bigint PRIMARY KEY, shop_code text COLLATE folded NOT NULL);
         INSERT INTO till VALUES (10, 'Ann'), (11, 'ann'), (12, 'bob'), (13, 'bob')",
    )
    .await;
    let kept = unit(lab.pool(), For::Job, async {
        let first = Shop::tills.order_by(Till::id.asc()).limit(1);
        let shops = Repo::<Shop>::unscoped().order_by(Shop::id.asc());
        let read = shops.with(first).all().await?;
        let read = read.iter().map(|(shop, tills)| {
            let tills: Vec<i64> = tills.iter().map(|till| till.id).collect();
            (shop.id, tills)
        });
        let read: Vec<_> = read.collect();
        assert_eq!(read, [(1, vec![10]), (2, vec![10]), (3, vec![12])]);
        // And so is what a window counts.
        let counted = expression!("count(*) OVER ()" as i64);
        let counted = Shop::tills.order_by(Till::id.asc()).with(counted);
        let shops = Repo::<Shop>::unscoped().order_by(Shop::id.asc());
        let read = shops.with(counted).all().await?;
        let read = read.iter().map(|(_, tills)| {
            let tills = tills.iter().map(|(till, of)| (till.id, *of));
            tills.collect::<Vec<_>>()
        });
        let both = [(10, 2), (11, 2)];
        assert_eq!(read.collect::<Vec<_>>(), [both, both, [(12, 2), (13, 2)]]);
        Ok(())
    });
    kept.await.expect("what stands");
}

#[entity]
struct Rider {
    id: i64,
    helmet: HasOne<Helmet>,
}

#[expect(dead_code, reason = "what a helmet holds is read by the database")]
#[entity]
struct Helmet {
    id: i64,
    #[column(unique)]
    rider_id: i64,
    rider: BelongsTo<Rider>,
    lent: bool,
    deleted_at: Option<Timestamp>,
}

/// The one row that points to another is joined, as the one a key finds is: one missing, one deleted
/// and one its caller may not read are alike.
#[tokio::test]
async fn the_one_row_that_points_to_another_is_read_with_it_or_after() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE rider (id bigint PRIMARY KEY);
         INSERT INTO rider SELECT generate_series(1, 4);
         CREATE TABLE helmet (id bigint PRIMARY KEY, rider_id bigint NOT NULL UNIQUE,
             lent boolean NOT NULL, deleted_at timestamptz);
         INSERT INTO helmet VALUES (10, 1, false, NULL), (30, 3, false, now()), (40, 4, true, NULL)",
    )
    .await;
    let caller = For::Caller(ability(|rules| {
        rules.can(Read, Rider);
        rules.can(Read, Helmet).when(Helmet::lent.eq(false));
    }));
    let logs = LogCapture::install();
    let kept = unit(lab.pool(), caller, async {
        let riders = || Repo::<Rider>::scoped(Read).order_by(Rider::id.asc());
        let ids = |read: Vec<(Rider, Option<Helmet>)>| -> Vec<(i64, Option<i64>)> {
            let ids = |(rider, on): (Rider, Option<Helmet>)| (rider.id, on.map(|on| on.id));
            read.into_iter().map(ids).collect()
        };
        let stands = [(1, Some(10)), (2, None), (3, None), (4, None)];
        assert_eq!(ids(riders().with(Rider::helmet).all().await?), stands);
        assert_eq!(reads(&logs), 1, "joined");
        let loaded = Repo::<Rider>::load(riders().all().await?, Rider::helmet);
        assert_eq!(ids(loaded.await?), stands);
        Ok(())
    });
    kept.await.expect("what stands");
}

#[column_enum(type = "mood")]
enum Mood {
    Calm,
    Wild,
}

#[entity]
struct Crew {
    id: i64,
    #[column(unique)]
    grade: Decimal,
    #[column(unique)]
    since: Timestamp,
    #[column(unique)]
    mood: Mood,
    #[column(unique)]
    pull: f64,
    #[relation(key = grade, to = grade)]
    graded: HasMany<Hand>,
    #[relation(key = since, to = since)]
    dated: HasMany<Hand>,
    #[relation(key = mood, to = mood)]
    alike: HasMany<Hand>,
    #[relation(key = pull, to = pull)]
    pulled: HasMany<Hand>,
}

#[expect(dead_code, reason = "what a hand holds is read by the database")]
#[entity]
struct Hand {
    id: i64,
    grade: Decimal,
    #[relation(key = grade, to = grade)]
    by_grade: BelongsTo<Crew>,
    since: Timestamp,
    #[relation(key = since, to = since)]
    by_since: BelongsTo<Crew>,
    mood: Mood,
    #[relation(key = mood, to = mood)]
    by_mood: BelongsTo<Crew>,
    pull: f64,
    #[relation(key = pull, to = pull)]
    by_pull: BelongsTo<Crew>,
}

/// A `numeric` of another scale, an instant said in another zone, a label and a negative zero.
#[tokio::test]
async fn a_key_of_any_type_finds_the_rows_the_database_does() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TYPE mood AS ENUM ('calm', 'wild');
         CREATE TABLE crew (id bigint PRIMARY KEY, grade numeric NOT NULL, since timestamptz NOT NULL,
             mood mood NOT NULL, pull double precision NOT NULL);
         CREATE TABLE hand (LIKE crew);
         INSERT INTO crew VALUES (1, 1.50, '2026-01-01 00:00:00.123456Z', 'calm', 0),
             (2, 2, '2026-01-02Z', 'wild', 1.5);
         INSERT INTO hand VALUES (10, 1.5, '2026-01-01 02:00:00.123456+02', 'calm', '-0'),
             (11, 1.500, '2026-01-01 00:00:00.123456Z', 'calm', 0), (12, 2.0, '2026-01-02Z', 'wild', 1.5)",
    )
    .await;
    let kept = unit(lab.pool(), For::Job, async {
        let crews = || Repo::<Crew>::unscoped().order_by(Crew::id.asc());
        let of = |hands: &[Hand]| {
            let mut ids: Vec<_> = hands.iter().map(|hand| hand.id).collect();
            ids.sort_unstable();
            ids
        };
        let read = crews().with(Crew::graded).with(Crew::dated);
        for (crew, graded, dated, alike, pulled) in
            read.with(Crew::alike).with(Crew::pulled).all().await?
        {
            let hands = if crew.id == 1 { vec![10, 11] } else { vec![12] };
            for found in [&graded, &dated, &alike, &pulled] {
                assert_eq!(of(found), hands, "{}", crew.id);
            }
        }
        // And from the row in hand, whose label is its variant.
        for (crew, alike) in Repo::<Crew>::unscoped()
            .load(crews().all().await?, Crew::alike)
            .await?
        {
            assert_eq!(alike.len(), if crew.id == 1 { 2 } else { 1 });
        }
        Ok(())
    });
    kept.await.expect("what stands");
}

/// What a condition's SQL calls may write, and is undone with what a statement after it is refused,
/// whether the rows it is read for are held already or read with it.
#[tokio::test]
async fn a_load_that_may_write_is_kept_whole_or_not_at_all() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE TABLE note (post_id bigint);
         CREATE FUNCTION noted(id bigint) RETURNS boolean LANGUAGE plpgsql AS \
         $$ BEGIN INSERT INTO note VALUES (id); RETURN true; END $$",
    )
    .await;
    let pool = lab.pool();
    let load = |said: &'static str, held: bool| {
        let comments = Post::comments.filter(condition!("1 / pg_catalog.length({said}) >= 0"));
        let posts = Author::posts.filter(condition!("noted({Post::id})"));
        let caller = For::Caller(ability(|rules| {
            rules.tenant(1).can(Read, (Author, Post, Comment));
        }));
        unit_under(TransactionPolicy::Pool, pool.clone(), caller, async move {
            let posts = posts.with(comments);
            let read = match held {
                true => Repo::<Author>::load(author(1), posts).await?,
                false => {
                    let hers = Repo::<Author>::scoped(Read).with(posts).find_by_id(1);
                    hers.await?.expect("ada")
                }
            };
            Ok(posts_of(
                &read.1.into_iter().map(|it| it.0).collect::<Vec<_>>(),
            ))
        })
    };
    for held in [true, false] {
        let logs = LogCapture::install();
        let Err(Failed::Repo(_)) = load("", held).await else {
            panic!("a division by zero");
        };
        let refused = logs.find(ORM, "statement");
        let begun = refused
            .iter()
            .filter(|line| line.field("text").as_deref() == Some("BEGIN"));
        assert_eq!(begun.count(), 1, "{held}");
        let kept: Vec<(i64,)> = lab.rows("SELECT post_id FROM note").await;
        assert_eq!(kept, [], "{held}");
        assert_eq!(load("a", held).await.expect("rows"), [110]);
        let kept: Vec<(i64,)> = lab.rows("DELETE FROM note RETURNING post_id").await;
        // The server may ask it of a post before it looks whose it is.
        assert!(kept.contains(&(110,)), "{held}: {kept:?}");
    }
}
