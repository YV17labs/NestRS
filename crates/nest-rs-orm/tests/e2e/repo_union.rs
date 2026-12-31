//! Covers `src/repo_union.rs`: a union answers what its sides do, each held to its own caller.

use std::cmp::Reverse;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Ability, Read};
use nest_rs_core::Secret;
use nest_rs_database::__private::{BelongsTo, Expression, Json, Timestamp, Value};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect, RepoUnion};
use nest_rs_orm_macros::{entity, expression};

use crate::BLOG;
use crate::blog::{Author, Comment, Failed, For, Post, PostStatus, ability, forbidden, unit};
use crate::lab::Lab;
use crate::repo_select::{of_all, posts_of};

/// The author of a post, or who pinned a comment, and what it says.
type Row = (Option<i64>, String);

fn posts() -> RepoSelect<Post> {
    Repo::scoped(Read)
}

fn every_post() -> RepoSelect<Post> {
    Repo::unscoped().limit(None)
}

/// What each side of a union reads: values of one entity, of another, within bounds, and groups.
macro_rules! side {
    ($side:expr, |$select:ident| $then:expr) => {
        match $side {
            0 => {
                let $select = posts().select((Post::author_id, Post::title));
                $then
            }
            1 => {
                let comments = Repo::<Comment>::scoped(Read);
                let $select = comments.select((Comment::pinned_by, Comment::body));
                $then
            }
            2 => {
                let last = every_post().order_by(Post::id.desc()).offset(1).limit(4);
                let $select = last.select((Post::author_id, Post::title));
                $then
            }
            _ => {
                let $select = posts().group_by(Post::author_id).with(Post::title.max());
                $then
            }
        }
    };
}

/// The two sides after one of posts, and whether each leaves out a row alike one before it.
type Sides = [(usize, bool); 2];

fn united(sides: Sides) -> RepoUnion<Post, Row> {
    let first = posts().select((Post::author_id, Post::title));
    let [(second, once), third] = sides;
    let two = side!(second, |select| match once {
        true => first.union(select),
        false => first.union_all(select),
    });
    side!(third.0, |select| match third.1 {
        true => two.union(select),
        false => two.union_all(select),
    })
}

/// The same, done to what each side answers alone.
async fn by_hand(sides: Sides) -> Result<Vec<Row>, RepoError> {
    let mut rows: Vec<Row> = side!(0, |select| select.all().await?);
    for (side, once) in sides {
        rows.extend(side!(side, |select| select.all().await?));
        rows.sort();
        if once {
            rows.dedup();
        }
    }
    Ok(rows)
}

#[tokio::test]
async fn a_union_answers_what_its_sides_do() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "UPDATE post SET title = (ARRAY['ada', 'bob', 'mal'])[1 + id % 3];
         UPDATE comment SET body = (ARRAY['ada', 'bob', 'mal', 'eve'])[1 + id % 4],
             pinned_by = nullif(id % 6, 0)",
    )
    .await;
    let longer = || -> Expression<Post, String> { expression!("{Post::title} || 'a'" as String) };
    // A null is the greatest, as the server puts it.
    let author = |row: &Row| row.0.unwrap_or(i64::MAX);
    let kept = unit(lab.pool(), of_all(1), async {
        for (second, once, again) in (1..4).flat_map(|side| {
            [
                (side, false, false),
                (side, true, false),
                (side, false, true),
            ]
        }) {
            let sides = [(second, once), (1 + second % 3, again)];
            let mut rows = by_hand(sides).await?;
            let read: Vec<Row> = {
                let mut read = united(sides).all().await?;
                read.sort();
                read
            };
            assert_eq!(read, rows, "{sides:?}");
            assert_eq!(united(sides).count().await?, rows.len() as u64, "{sides:?}");
            for order in 0..4 {
                let ordered = || match order {
                    0 => united(sides).order_by(Post::title.desc()),
                    1 => united(sides).order_by(Post::author_id.asc().nulls_first()),
                    2 => united(sides)
                        .order_by(Post::author_id.gt(2).desc())
                        .order_by(Post::title.asc()),
                    // By what is computed of a value they answer.
                    _ => united(sides)
                        .order_by(longer().asc())
                        .order_by(Post::author_id.desc().nulls_last()),
                };
                match order {
                    0 => rows.sort_by_key(|row| Reverse((row.1.clone(), author(row)))),
                    1 => rows.sort(),
                    2 => rows.sort_by_key(|row| (row.0 <= Some(2), row.1.clone(), author(row))),
                    _ => rows.sort_by_key(|row| (row.1.clone(), Reverse(row.0))),
                }
                let said = format!("{sides:?}, by {order}");
                assert_eq!(ordered().all().await?, rows, "{said}");
                let mut paged = Vec::new();
                for page in 0..=rows.len().div_ceil(5) as u64 {
                    let page = ordered().offset(page * 5).limit(5);
                    let counted = page.clone().count().await?;
                    let read = page.all().await?;
                    assert_eq!(counted, read.len() as u64, "{said}");
                    paged.extend(read);
                }
                assert_eq!(paged, rows, "{said}, page by page");
            }
        }
        Ok(())
    });
    kept.await.expect("the rows of each");
}

#[tokio::test]
async fn an_order_of_a_union_goes_by_what_its_first_side_answers() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE post SET status = 'published' WHERE id % 20 = 10")
        .await;
    let read = unit(lab.pool(), of_all(1), async {
        let of = |from: i64| {
            posts()
                .filter(Post::id.gte(from))
                .filter(Post::id.lt(from + 30))
        };
        let both = of(100).select((Post::status, Post::id));
        let both = both.union_all(of(130).select((Post::status, Post::id)));
        let said = Post::status.in_order_of([PostStatus::Published, PostStatus::Draft]);
        let ordered = both.clone().order_by(said).order_by(Post::id.desc());
        let ordered = ordered.all().await?.into_iter().map(|(_, id)| id);
        assert_eq!(ordered.collect::<Vec<_>>(), [150, 130, 110, 140, 120, 100]);
        let refused = both.order_by(Post::title.asc()).statement();
        let refused = refused.expect("a statement").values().iter().any(|value| {
            matches!(value, Value::Refused(_, why)
                if why.contains("goes by a value its first side answers"))
        });
        assert!(refused);
        // By what a group adds up to, answered under a name of its own.
        let groups = || posts().group_by(Post::author_id).with(Post::id.count());
        let groups = groups()
            .union_all(groups())
            .order_by(Post::id.count().desc());
        assert_eq!(groups.limit(3).all().await?.len(), 3);
        Ok(())
    });
    read.await.expect("answers");
}

/// One who reads every column of the posts of org 1 but their slug.
fn half_told() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Post).fields((Post::id, Post::title));
    }))
}

/// One who reads the posts of org 1's authors, whom the server joins to them: 130 is by `eve`.
fn of_its_authors(rules: &mut RowRules<'_>) {
    rules.can(Read, Author);
    rules
        .can(Read, Post)
        .when(Post::author.has(Author::org_id.eq(1)));
}

/// The columns `read` is refused for, sent by one who may not read a slug.
async fn withheld<R: Send>(
    lab: &Lab,
    read: impl Future<Output = Result<R, RepoError>> + Send,
) -> Vec<String> {
    match unit(lab.pool(), half_told(), read).await {
        Err(Failed::Repo(refused)) => forbidden::<()>(Err(refused)),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("answered"),
    }
}

#[tokio::test]
async fn each_side_of_a_union_is_held_to_its_own_caller() {
    let lab = Lab::holding(BLOG).await;
    let every = || every_post().select(Post::id);
    let own = || posts().select(Post::id);
    let read = unit(lab.pool(), of_all(1), async {
        Ok([
            every().union_all(own()).count().await?,
            own().union(every()).count().await?,
        ])
    });
    assert_eq!(read.await.expect("answers"), [18, 12]);
    let slugs = || posts().select(Post::slug);
    let titles = || every_post().select(Post::title);
    for union in [slugs().union(titles()), titles().union_all(slugs())] {
        assert_eq!(withheld(&lab, union.clone().all()).await, ["slug"]);
        assert_eq!(withheld(&lab, union.clone().count()).await, ["slug"]);
        let job = format!("{:?}", unit(lab.pool(), For::Job, union.all()).await);
        assert!(job.contains("a job works for no one"), "{job}");
    }
    // What an order asks by a select, it asks of the caller of that one.
    let slug = posts().filter(Post::slug.eq("p110")).count();
    let by: Expression<Post, i64> = expression!("{Post::id} * {slug}" as i64);
    let ordered = every().union_all(every()).order_by(by.asc());
    assert_eq!(withheld(&lab, ordered.all()).await, ["slug"]);
    // Everyone's stand on either side with nothing more said of them.
    let whole = unit(lab.pool(), of_all(1), async {
        let every = || Repo::<Post>::unscoped();
        Ok([
            every().union_all(every()).count().await?,
            every().union(posts()).count().await?,
            posts().union(every()).count().await?,
        ])
    });
    assert_eq!(whole.await.expect("answers"), [24, 12, 12]);
    let nobody = unit(lab.pool(), For::Nobody, async {
        let none = own().union_all(own()).all().await?.len();
        Ok([none, own().union(every()).all().await?.len()])
    });
    assert_eq!(nobody.await.expect("answers"), [0, 12]);
    // 130 and 131 are out of reach, and fail what is computed of them.
    let share = || expression!("1 / (({Post::id} - 130) * ({Post::id} - 131))" as i64);
    let failing = unit(lab.pool(), For::Caller(ability(of_its_authors)), async {
        let both = posts().select(share()).union(posts().select(share()));
        both.order_by(share().asc()).limit(3).all().await
    });
    assert_eq!(failing.await.expect("answers"), [0]);
}

/// What a union asks of the rows it answers whole is asked of the caller of each side.
#[tokio::test]
async fn an_order_of_whole_rows_is_asked_of_each_caller() {
    let lab = Lab::holding(BLOG).await;
    let ordered = |union: RepoUnion<Post, Post>| union.order_by(Post::slug.asc());
    for union in [
        ordered(posts().union_all(posts())),
        ordered(posts().union_all(every_post())),
        ordered(every_post().union(posts())),
        ordered(every_post().union(every_post())).union_all(posts()),
    ] {
        assert_eq!(withheld(&lab, union.all()).await, ["slug"]);
    }
    // One of a column they may read, and one of everyone's rows, is answered. How many there are
    // goes by no order.
    let read = unit(lab.pool(), half_told(), async {
        let titled = posts().union_all(posts()).order_by(Post::title.asc());
        let every = ordered(every_post().union(every_post()));
        let counted = ordered(posts().union_all(posts())).count().await?;
        Ok((titled.all().await?.len(), every.all().await?.len(), counted))
    });
    assert_eq!(read.await.expect("answers"), (12, 12, 12));
}

/// Another reading of `post`, with every kind of column one answers.
#[entity(table = "post")]
#[expect(dead_code, reason = "each is read by its `Debug`")]
struct Heavy {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    author_id: Option<i64>,
    author: BelongsTo<Author>,
    title: String,
    status: PostStatus,
    labels: Vec<String>,
    settings: Json<serde_json::Value>,
    token: Secret<String>,
    #[column(generated = virtual)]
    weight: i64,
    deleted_at: Option<Timestamp>,
}

/// What its caller may not read fails the weight of 130 and 131.
const HEAVY: &str = "
ALTER TABLE post ADD labels text[] NOT NULL DEFAULT '{a,b}',
    ADD settings jsonb NOT NULL DEFAULT '{\"n\": 1}', ADD token text NOT NULL DEFAULT 'told',
    ADD weight bigint GENERATED ALWAYS AS (1000 / ((id - 130) * (id - 131))) VIRTUAL;
UPDATE post SET status = 'published' WHERE id % 20 = 10;
UPDATE post SET title = (ARRAY['ada', 'bob', 'mal'])[1 + (id / 10) % 3]";

fn heavy_ones() -> Ability {
    ability(|rules| {
        rules.can(Read, Author);
        let theirs = Heavy::author.has(Author::org_id.eq(1));
        rules.can(Read, Heavy).when(theirs);
    })
}

#[tokio::test]
async fn whole_rows_are_united_as_their_selects_answer_them() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(HEAVY).await;
    let told =
        |rows: Vec<Heavy>| -> Vec<String> { rows.iter().map(|row| format!("{row:?}")).collect() };
    let read = unit(lab.pool(), For::Caller(heavy_ones()), async {
        let rows = || Repo::<Heavy>::scoped(Read);
        // The last two and the first two, whole.
        let last = || rows().order_by(Heavy::id.desc()).limit(2);
        let first = || rows().order_by(Heavy::id.asc()).limit(2);
        let both = last().union_all(first()).order_by(Heavy::id.desc());
        let mut apart = last().all().await?;
        apart.extend(first().all().await?.into_iter().rev());
        assert_eq!(told(both.all().await?), told(apart));
        // One row both sides meet is one of them.
        let once = rows().union(rows()).order_by(Heavy::weight.asc());
        let alone = rows().order_by(Heavy::weight.asc()).all().await?;
        assert_eq!(told(once.all().await?), told(alone));
        Ok(())
    });
    read.await.expect("answers");
}

/// Read of each side the rows it may hold, a page answers what all of them would.
#[tokio::test]
async fn a_page_of_whole_rows_is_one_of_them_all() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE post SET title = (ARRAY['ada', 'bob', 'mal'])[1 + (id / 10) % 3]")
        .await;
    let read = unit(lab.pool(), of_all(1), async {
        let from = |from: i64| posts().filter(Post::id.gte(from));
        let both = || from(100).union_all(from(120)).order_by(Post::title.desc());
        let every = posts_of(&both().all().await?);
        assert_eq!(every.len(), 10);
        let mut paged = Vec::new();
        for page in 0..4 {
            let page = both().limit(3).offset(page * 3);
            // Read past what a page holds, a side is read whole.
            let text = page.clone().statement()?.text().to_owned();
            assert_eq!(text.matches(" ORDER BY 5 DESC, 1 DESC LIMIT ").count(), 2);
            paged.extend(posts_of(&page.all().await?));
        }
        assert_eq!(paged, every);
        Ok(())
    });
    read.await.expect("answers");
}

/// One whose titles the database sorts by their bytes.
#[expect(dead_code, reason = "its columns are what is asked")]
#[entity]
struct Song {
    id: i64,
    title: String,
}

/// One whose names it sorts as it does any text.
#[expect(dead_code, reason = "its columns are what is asked")]
#[entity]
struct Film {
    id: i64,
    name: String,
}

const LIBRARY: &str = "
CREATE TABLE song (id bigint PRIMARY KEY, title text COLLATE \"C\" NOT NULL);
CREATE TABLE film (id bigint PRIMARY KEY, name varchar NOT NULL);
INSERT INTO song VALUES (1, 'b'), (2, 'Z'), (3, 'a'), (4, 'C');
INSERT INTO film VALUES (1, 'd'), (2, 'A'), (3, 'c'), (4, 'B'), (5, 'z')";

/// The rows of `$union` in its order, which its pages of two are.
macro_rules! paged {
    ($union:expr) => {{
        let union = $union;
        let every = union.clone().all().await?;
        let mut paged = Vec::new();
        for page in 0..=every.len() as u64 / 2 {
            let page = union.clone().limit(2).offset(page * 2);
            paged.extend(page.all().await?);
        }
        assert_eq!(paged, every);
        every
    }};
}

/// A side answers what its select does alone: a text where it is one, and else a refusal.
#[tokio::test]
async fn a_side_that_answers_no_text_is_refused_as_its_select_is() {
    let mut lab = Lab::new().await;
    lab.execute(LIBRARY).await;
    lab.execute("CREATE TYPE mood AS ENUM ('sad'); CREATE DOMAIN tag AS text")
        .await;
    type Computed = fn() -> Expression<Song, String>;
    let ways: [(&str, bool, Computed); 8] = [
        ("a text", true, || {
            expression!("{Song::title} || 'a'" as String)
        }),
        ("a varchar", true, || {
            expression!("{Song::title}::varchar" as String)
        }),
        ("one of no type", true, || expression!("'a'" as String)),
        ("a domain", true, || {
            expression!("{Song::title}::tag" as String)
        }),
        ("a number", false, || expression!("{Song::id}" as String)),
        ("an enum", false, || expression!("'sad'::mood" as String)),
        ("bytes", false, || {
            expression!("{Song::title}::bytea" as String)
        }),
        ("a day", false, || {
            expression!("'2026-01-01'::date" as String)
        }),
    ];
    for (way, answered, text) in ways {
        let songs = || Repo::<Song>::unscoped().select(text());
        let alone = unit(lab.pool(), For::Job, songs().all()).await;
        assert_eq!(alone.is_ok(), answered, "{way}: {alone:?}");
        let both = songs().union_all(songs()).order_by(text().asc());
        let both = unit(lab.pool(), For::Job, both.limit(8).all()).await;
        assert_eq!(both.is_ok(), answered, "{way}: {both:?}");
    }
}

/// Each side would sort its texts in an order of its own, and a page hold the first of neither.
#[tokio::test]
async fn the_pages_of_two_collations_are_the_rows_of_them_all() {
    let mut lab = Lab::new().await;
    lab.execute(LIBRARY).await;
    let read = unit(lab.pool(), For::Job, async {
        let songs = || Repo::<Song>::unscoped();
        let films = || Repo::<Film>::unscoped();
        let titles = || songs().select(Song::title);
        let names = || films().select(Film::name);
        let up = paged!(titles().union_all(names()).order_by(Song::title.asc()));
        assert_eq!(up, ["a", "A", "b", "B", "c", "C", "d", "z", "Z"]);
        let turned = names().union_all(titles());
        assert_eq!(paged!(turned.order_by(Film::name.asc())), up);
        let mut down = paged!(titles().union_all(names()).order_by(Song::title.desc()));
        down.reverse();
        assert_eq!(down, up);
        assert_eq!(
            paged!(titles().union(names()).order_by(Song::title.asc())),
            up
        );
        // A column of its own collation takes up a page by the order of the union where it says so.
        let (mut taken, mut last) = (Vec::new(), String::new());
        loop {
            let title: Expression<Song, String> =
                expression!("{Song::title} COLLATE \"default\"" as String);
            let titles = titles().filter(title.gt(last.as_str()));
            let both = titles.union_all(names().filter(Film::name.gt(last.as_str())));
            let page = both.order_by(Song::title.asc()).limit(2).all().await?;
            let Some(end) = page.last() else { break };
            last.clone_from(end);
            taken.extend(page);
        }
        assert_eq!(taken, up);
        // What closes an order is a text too.
        let keyed = songs().select((Song::id, Song::title));
        let keyed = keyed.union_all(films().select((Film::id, Film::name)));
        paged!(keyed.order_by(Song::id.asc()));
        let grouped = songs().group_by(Song::title.ignore_case());
        let grouped = grouped.having(Song::title.ignore_case().max().ne(""));
        let films = films().group_by(Film::name.ignore_case());
        let grouped = grouped.union_all(films);
        paged!(grouped.order_by(Song::title.ignore_case().asc()));
        Ok(())
    });
    read.await.expect("answers");
}
