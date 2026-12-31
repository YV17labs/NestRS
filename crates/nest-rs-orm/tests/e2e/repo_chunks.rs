//! Covers `src/repo_chunks.rs`: a table walked piece by piece, by its key.

use std::fmt::Debug;
use std::pin::pin;
use std::time::Duration;

use futures_util::poll;
use nest_rs_authz::Read;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, Decimal, Entity, Timestamp, Writable,
};
use nest_rs_database::TransactionPolicy;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{column_enum, entity, expression};
use nest_rs_testing::LogCapture;
use uuid::Uuid;

use crate::BLOG;
use crate::blog::{Author, For, NewPost, Post, unit, unit_under};
use crate::lab::Lab;
use crate::repo_aggregate::{PLANS, sales, seller, set, shopkeeper};
use crate::repo_select::{of, posts_of, reads};
use crate::sales::{SALES, Sale, Shop};

/// The rows every piece of `select` answers, end to end, and the size of each.
async fn walked<E, R>(
    select: RepoSelect<E, R>,
    size: u64,
) -> Result<(Vec<R>, Vec<usize>), RepoError>
where
    E: Writable,
    R: Send + 'static,
{
    let (mut chunks, mut rows, mut sizes) = (select.chunks(size), Vec::new(), Vec::new());
    while let Some(piece) = chunks.next().await? {
        sizes.push(piece.len());
        rows.extend(piece);
    }
    assert!(chunks.next().await?.is_none(), "none after the last");
    Ok((rows, sizes))
}

#[tokio::test]
async fn a_walk_answers_each_row_once_though_the_loop_erases_it() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    // One in four is a live post of org 1, among deleted ones and those of org 2.
    lab.execute(
        "INSERT INTO post (id, org_id, slug, title, created_at, updated_at, deleted_at)
         SELECT 1000 + n, 1 + n % 2, 'w' || n, 'Walked', now(), now(),
             CASE WHEN n % 4 > 1 THEN now() END
         FROM generate_series(1, 8000) n",
    )
    .await;
    let kept = unit(lab.pool(), of(1), async {
        let walked = Repo::<Post>::scoped(Read).filter(Post::title.eq("Walked"));
        let (before, mut walked) = (reads(&logs), walked.chunks(500));
        let mut met: Vec<i64> = Vec::new();
        while let Some(posts) = walked.next().await? {
            assert_eq!(posts.len(), 500);
            let ids = posts_of(&posts);
            met.extend(&ids);
            Repo::<Post>::delete_many(Post::id.is_in(ids)).await?;
        }
        assert_eq!(reads(&logs) - before, 5);
        Ok(met)
    });
    let met = kept.await.expect("each of them");
    let each: Vec<i64> = (1..=2000).map(|n| 1000 + 4 * n).collect();
    assert_eq!(met, each);
    assert!(
        lab.is("(SELECT count(*) FROM post WHERE title = 'Walked') = 6000")
            .await
    );
}

/// What `select` answers in the order of the key by `size`, piece by piece as in one read, and in
/// `sent` reads of it.
async fn alike<R: Debug + Send + 'static>(
    logs: &LogCapture,
    said: &str,
    select: RepoSelect<Post, R>,
    (size, sent): (u64, usize),
) -> Result<(), RepoError> {
    let of_posts = || {
        let lines = logs.find(nest_rs_database::__private::target::ORM, "statement");
        let texts = lines.iter().filter_map(|line| line.field("text"));
        texts
            .filter(|text| text.contains(r#"FROM "post" AS t1"#))
            .count()
    };
    let whole = select.clone().order_by(Post::id.asc()).all().await?;
    let before = of_posts();
    let (rows, sizes) = walked(select, size).await?;
    assert_eq!(format!("{rows:?}"), format!("{whole:?}"), "{said}");
    assert_eq!(of_posts() - before, sent, "{said}: {sizes:?}");
    let (last, full) = sizes.split_last().unwrap_or((&0, &[]));
    let full = full.iter().all(|read| Ok(*read) == usize::try_from(size));
    assert!(full && (*last > 0 || sizes.is_empty()), "{said}: {sizes:?}");
    Ok(())
}

#[tokio::test]
async fn a_walk_answers_what_its_select_does() {
    let logs = LogCapture::install();
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
         SELECT 1000 + n, 1, 1 + n % 5, 'w' || n, 'Walked ' || 40 - n, now(), now()
         FROM generate_series(1, 34) n;
         ANALYZE post",
    )
    .await;
    // Forty of them.
    let posts = || Repo::<Post>::scoped(Read);
    let of_ada = || Author::posts.order_by(Post::title.desc());
    let kept = unit(lab.pool(), of(1), async {
        for (size, sent) in [(7, 6), (10, 5), (39, 2), (40, 2), (41, 1), (1, 41)] {
            alike(&logs, "all", posts(), (size, sent)).await?;
        }
        alike(&logs, "none", posts().filter(Post::id.lt(0)), (7, 1)).await?;
        alike(
            &logs,
            "some",
            posts().filter(Post::slug.starts_with("w3")),
            (3, 3),
        )
        .await?;
        for (limit, sent) in [(0, 0), (5, 1), (7, 1), (15, 3), (21, 3), (40, 6), (99, 6)] {
            alike(&logs, "a limit", posts().limit(limit), (7, sent)).await?;
        }
        let from = |id: i64| {
            let these = Repo::<Author>::scoped(Read).filter(Author::id.gte(id));
            Post::author_id.is_in(these.select(Author::id))
        };
        let by = posts().filter(from(1) & !from(5));
        alike(&logs, "by a select", by, (3, 3)).await?;
        alike(&logs, "an offset", posts().offset(13), (9, 4)).await?;
        alike(&logs, "past the last", posts().offset(40), (9, 1)).await?;
        let page = || posts().offset(13).limit(20);
        alike(&logs, "a page", page(), (6, 4)).await?;
        alike(&logs, "a page that ends full", page(), (5, 4)).await?;
        alike(&logs, "beside", posts().with(Post::author), (9, 5)).await?;
        let comments = posts().with(Post::author).with(Post::comments);
        alike(&logs, "beside, and lists", comments, (9, 5)).await?;
        let titles = posts().select((Post::title, Post::created_at));
        alike(&logs, "chosen", titles.clone(), (9, 5)).await?;
        let titles = titles.with(Post::author).with(Post::comments);
        alike(&logs, "chosen, and beside", titles, (9, 5)).await?;
        let twice = posts().select(expression!("{Post::id} * 2" as i64));
        alike(&logs, "computed", twice, (9, 5)).await?;
        let twice = expression!("{Post::id} * 2" as i64);
        let name = expression!("lower({Author::name})" as String);
        let beside = posts().with(twice).with(Post::author.with(name));
        alike(&logs, "values beside", beside, (9, 5)).await?;
        alike(&logs, "of one", posts().of(of_ada(), 1), (3, 3)).await?;
        let last = of_ada().limit(5);
        alike(&logs, "the last of one", posts().of(last, 1), (2, 3)).await?;
        let every = Repo::<Post>::with_tombstones(Read);
        alike(&logs, "with the deleted", every, (9, 6)).await?;
        let everyones = Repo::<Post>::unscoped().limit(None);
        alike(&logs, "everyone's", everyones, (9, 6)).await?;
        // From the last one down, all it says beside.
        let down = posts().offset(3).limit(20).select(Post::title);
        let down = down.with(Post::author).order_by(Post::id.desc());
        let whole = down.clone().all().await?;
        let (rows, sizes) = walked(down, 8).await?;
        assert_eq!(format!("{rows:?}"), format!("{whole:?}"));
        assert_eq!(sizes, [8, 8, 4]);
        Ok(())
    });
    kept.await.expect("the same rows");
}

#[tokio::test]
async fn a_row_out_of_reach_fails_no_piece_and_no_lock() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    // The sales of org 2 weigh nothing.
    let share = || expression!("100 / {Sale::weight}" as i64);
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (who, shares) in [
            (seller as fn() -> For, &[100, 50, 33, 25][..]),
            (shopkeeper, &[100, 50, 33]),
        ] {
            let read = unit(lab.pool(), who(), async {
                let walk = |rows: RepoSelect<Sale>| walked(rows.select(share()), 2);
                assert_eq!(walk(sales()).await?.0, shares, "{plan}");
                assert_eq!(walk(sales().filter(share().gt(30))).await?.0, [100, 50, 33]);
                let held = sales().select(share()).for_update().all().await?;
                assert_eq!(held, shares, "{plan}");
                let light = sales().filter(share().gt(30)).order_by(share().asc());
                let light = light.select(Sale::id).limit(2).for_share().all().await?;
                assert_eq!(light, [3, 2], "{plan}");
                Ok(())
            });
            read.await.expect(plan);
        }
        // Everyone's, by a filter of theirs alone.
        let read = unit(lab.pool(), For::Job, async {
            let of_org = || Sale::shop.has(Shop::org_id.eq(1));
            let rows = || Repo::<Sale>::unscoped().limit(None).filter(of_org());
            assert_eq!(walked(rows().select(share()), 2).await?.0, [100, 50, 33]);
            let held = rows().select(share()).for_update().all().await?;
            assert_eq!(held, [100, 50, 33], "{plan}");
            Ok(())
        });
        read.await.expect(plan);
    }
}

#[column_enum(type = "walked_mood")]
enum WalkedMood {
    Zen,
    Calm,
    Angry,
}

/// An entity whose key is a column of each type, its table filled as it says.
macro_rules! keyed_by {
    ($($entity:ident: $key:ty, $sql:literal, $filled:literal;)+) => {
        $(
            #[entity]
            #[derive(PartialEq)]
            struct $entity {
                #[column(key)]
                key: $key,
                note: i64,
            }
        )+

        /// Each table, and forty rows of it.
        fn tables() -> String {
            let each = [$(format!(
                "CREATE TABLE {table} (key {sql} PRIMARY KEY, note bigint NOT NULL);
                 INSERT INTO {table} SELECT {filled}, n FROM generate_series(1, 40) n;",
                table = $entity::info().table,
                sql = $sql,
                filled = $filled,
            )),+];
            each.concat()
        }

        async fn each_both_ways() -> Result<(), RepoError> {
            $(
                let rows = || Repo::<$entity>::unscoped().limit(None);
                for order in [$entity::key.asc(), $entity::key.desc()] {
                    let rows = rows().order_by(order);
                    let whole = rows.clone().all().await?;
                    assert_eq!(whole.len(), 40, stringify!($entity));
                    let (read, sizes) = walked(rows.clone(), 7).await?;
                    assert_eq!(read, whole, stringify!($entity));
                    assert_eq!(sizes, [7, 7, 7, 7, 7, 5]);
                    let (read, _) = walked(rows.select($entity::note), 7).await?;
                    let whole: Vec<i64> = whole.iter().map(|row| row.note).collect();
                    assert_eq!(read, whole, stringify!($entity));
                }
            )+
            Ok(())
        }
    };
}

keyed_by! {
    WalkedInt: i32, "integer", "n - 20";
    WalkedUuid: Uuid, "uuid", "md5(n::text)::uuid";
    // Letters its language puts together: `Éa` stands between `ea` and `eb`.
    WalkedText: String, r#"text COLLATE "fr-x-icu""#,
        "(ARRAY['e','é','E','É','z','Z','a','-a','œ',' '])[1 + n % 10] || chr(97 + n / 10)";
    WalkedVarchar: String, "varchar(9)", "(ARRAY['e','é','E','É'])[1 + n % 4] || n";
    // As many figures after the point as it was given.
    WalkedDecimal: Decimal, "numeric", "round((n - 20) / 4.0, n % 5 + 2)";
    WalkedDouble: f64, "double precision",
        "CASE n WHEN 1 THEN '-Infinity' WHEN 2 THEN 'Infinity' ELSE (n - 20) / 3.0::float8 END";
    WalkedInstant: Timestamp, "timestamptz",
        "timestamptz '2026-01-01T00:00:00.999997Z' + n * interval '1 microsecond'";
}

/// Told apart by three columns, each of which many rows hold alike.
#[entity]
#[derive(PartialEq)]
struct WalkedMember {
    #[column(key)]
    post_id: i64,
    #[column(key)]
    member: Uuid,
    #[column(key)]
    mood: WalkedMood,
    note: i64,
}

#[tokio::test]
async fn a_key_of_any_type_is_walked_both_ways() {
    let mut lab = Lab::new().await;
    lab.execute(&tables()).await;
    lab.execute(
        "CREATE TYPE walked_mood AS ENUM ('zen', 'calm', 'angry');
         CREATE TABLE walked_member (post_id bigint, member uuid, mood walked_mood,
             note bigint NOT NULL, PRIMARY KEY (post_id, member, mood));
         INSERT INTO walked_member
         SELECT post, md5(member::text)::uuid, mood, 100 * post + member
         FROM generate_series(1, 4) post, generate_series(1, 5) member,
             unnest(enum_range(NULL::walked_mood)) mood",
    )
    .await;
    let kept = unit(lab.pool(), For::Job, async {
        each_both_ways().await?;
        let rows = || Repo::<WalkedMember>::unscoped().limit(None);
        let up = rows().order_by(WalkedMember::post_id.asc()).all().await?;
        let mut down = up.clone();
        down.reverse();
        assert_eq!(up.len(), 60);
        for size in [1, 7, 60] {
            assert_eq!(walked(rows(), size).await?.0, up, "{size}");
            let each = rows().order_by(WalkedMember::post_id.desc());
            assert_eq!(walked(each.clone(), size).await?.0, down, "{size}");
            let each = each.order_by(WalkedMember::member.desc());
            assert_eq!(walked(each, size).await?.0, down, "{size}");
        }
        Ok(())
    });
    kept.await.expect("each of them");
}

#[tokio::test]
async fn a_row_inserted_during_a_walk_is_answered_where_it_is_ahead() {
    let lab = Lab::holding(BLOG).await;
    let post = |id: i64| {
        let new = NewPost {
            slug: format!("w{id}"),
            title: "Walked".into(),
        };
        let row = Repo::<Post>::unscoped().insert(new).set(Post::id, id);
        row.set(Post::org_id, 1).set(Post::author_id, None)
    };
    let kept = unit(lab.pool(), of(1), async {
        for (order, met) in [
            (Post::id.asc(), [100, 110, 120, 125, 130, 140, 150]),
            (Post::id.desc(), [150, 140, 130, 115, 110, 105, 100]),
        ] {
            let mut walk = Repo::<Post>::scoped(Read).order_by(order).chunks(3);
            let mut read = posts_of(&walk.next().await?.expect("a piece"));
            // One before the last key read, and one after it, whichever way it goes.
            let last = *read.last().expect("a row");
            let (behind, ahead) = if last == 120 { (115, 125) } else { (135, 105) };
            for id in [behind, ahead] {
                post(id).await?;
            }
            if last == 130 {
                Repo::<Post>::unscoped().delete(120).await?;
                Repo::<Post>::unscoped().delete(125).await?;
            }
            while let Some(piece) = walk.next().await? {
                read.extend(posts_of(&piece));
            }
            assert_eq!(read, met);
        }
        Ok(())
    });
    kept.await.expect("what is ahead");
}

/// The pool of an app on `lab`, as `config` says it otherwise.
pub(crate) fn pool_of(lab: &Lab, config: DatabaseConfig) -> DatabasePool {
    let url = lab.url().into();
    DatabasePool::new(&DatabaseConfig { url, ..config }).expect("a URL it takes")
}

#[tokio::test]
async fn a_walk_holds_no_connection_between_two_pieces() {
    let lab = Lab::holding(BLOG).await;
    let pool = pool_of(
        &lab,
        DatabaseConfig {
            max_connections: 1,
            ..DatabaseConfig::default()
        },
    );
    let read = unit_under(TransactionPolicy::Pool, pool.clone(), of(1), async {
        let (mut walk, mut read) = (Repo::<Post>::scoped(Read).chunks(4), 0);
        while let Some(posts) = walk.next().await? {
            // By another unit, which this one's connection would keep waiting.
            let own = unit(pool.clone(), of(1), Repo::<Post>::find_by_id(posts[0].id));
            assert!(own.await.expect("a connection").is_some());
            read += posts.len();
        }
        Ok(read)
    });
    assert_eq!(read.await.expect("each of them"), 6);
}

#[tokio::test]
async fn a_piece_is_read_under_the_rules_of_the_unit_that_asks() {
    let lab = Lab::holding(BLOG).await;
    let mut walk = Repo::<Post>::scoped(Read).chunks(2);
    for (org, met) in [(1, [100, 110]), (2, [200, 210]), (1, [0, 0]), (2, [0, 0])] {
        let piece = unit(lab.pool(), of(org), walk.next()).await;
        let piece = piece.expect("what they read");
        // Nothing of org 1 comes after 210, so it is the last.
        let ids = piece.map(|posts| posts_of(&posts));
        assert_eq!(ids, (met[0] > 0).then(|| met.to_vec()), "{org}");
    }
}

#[tokio::test]
async fn a_piece_refused_or_dropped_is_read_again() {
    let mut lab = Lab::holding(BLOG).await;
    let pool = pool_of(
        &lab,
        DatabaseConfig {
            statement_timeout: Duration::from_secs(1),
            ..DatabaseConfig::default()
        },
    );
    let mut other = lab.session().await;
    let read = unit_under(TransactionPolicy::Pool, pool, of(1), async {
        let mut walk = Repo::<Post>::scoped(Read).chunks(4);
        assert_eq!(posts_of(&walk.next().await?.expect("a piece")).len(), 4);
        crate::lab::run(&mut other, "BEGIN; LOCK TABLE post").await;
        let refused = walk.next().await.map(drop);
        assert!(
            matches!(refused, Err(RepoError::QueryCanceled(_))),
            "{refused:?}"
        );
        {
            let mut dropped = pin!(walk.next());
            assert!(poll!(dropped.as_mut()).is_pending());
            tokio::select! {
                _ = &mut dropped => panic!("the table is held"),
                () = lab.until_true(WAITS_FOR_A_LOCK) => {}
            }
        }
        crate::lab::run(&mut other, "ROLLBACK").await;
        let piece = walk.next().await?.expect("the same piece");
        assert!(walk.next().await?.is_none());
        Ok(posts_of(&piece))
    });
    assert_eq!(read.await.expect("a piece"), [140, 150]);
}

/// That a session of this database waits for one that holds a row, a name or a table.
pub(crate) const WAITS_FOR_A_LOCK: &str = "SELECT count(*) = 1 FROM pg_stat_activity \
     WHERE datname = current_database() AND wait_event_type = 'Lock'";
