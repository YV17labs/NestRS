//! Covers `src/repo_chunks.rs`: what a walk refuses, nothing being sent.

use nest_rs_orm::__private::{Repo, RepoError, RepoSelect, unqualified};
use nest_rs_orm_macros::expression;

use crate::blog::{Author, Failed, For, Post, Vote};
use crate::unserved;

const BY_ITS_KEY: &str = "goes by its key, up or down, and by no other order: read the rows whole \
                          with `all`, or order the walk by the key";

fn posts() -> RepoSelect<Post> {
    Repo::<Post>::unscoped().limit(None)
}

const WINDOW: &str = "a walk of `Post` computes no window, which each piece would count from its own \
                      first row: read the rows whole with `all`";

/// Sent, it would say that no server answers.
#[tokio::test]
async fn a_walk_of_no_row_or_in_another_order_is_refused_unsent_each_time_it_is_asked() {
    let votes = || Repo::<Vote>::unscoped().limit(None);
    let of_posts = || format!("a walk of `Post` {BY_ITS_KEY}");
    let of_votes = || format!("a walk of `Vote` {BY_ITS_KEY}");
    let place = || expression!("row_number() over (ORDER BY {Post::id})" as i64);
    let (next, tenfold) = (expression!("{place()} + 1" as i64), place() * 10);
    let nested = expression!("abs({tenfold})" as i64);
    macro_rules! refused {
        ($($walk:expr => $said:expr;)+) => {$(
            let mut walk = $walk;
            for asked in ["first", "again"] {
                let met = unserved(For::Job, async { walk.next().await.map(drop) }).await;
                let Err(Failed::Repo(RepoError::Other { .. })) = &met else {
                    panic!("{asked}: {met:?}");
                };
                let Err(Failed::Repo(met)) = met else { continue };
                assert_eq!(met.to_string(), $said, "{asked}");
            }
        )+};
    }
    refused! {
        posts().chunks(0) => "a chunk holds a row at least";
        posts().order_by(Post::title.asc()).chunks(5) => of_posts();
        posts().order_by(Post::id.asc()).order_by(Post::title.asc()).chunks(5) => of_posts();
        posts().order_by(Post::id.in_order_of([1])).chunks(5) => of_posts();
        posts().with(expression!("rank() over (ORDER BY {Post::title})" as i64)).chunks(5)
            => WINDOW;
        posts().with(place() + 1).chunks(5) => WINDOW;
        posts().with(!(place().gt(1) & Post::id.gt(1))).chunks(5) => WINDOW;
        posts().select(next).chunks(5) => WINDOW;
        posts().select((Post::id, nested)).chunks(5) => WINDOW;
        votes().order_by(Vote::author_id.asc()).chunks(5) => of_votes();
        votes().order_by(Vote::post_id.asc()).order_by(Vote::author_id.desc()).chunks(5)
            => of_votes();
    }
}

#[tokio::test]
async fn a_walk_goes_by_the_key_alone_whatever_order_a_relation_says() {
    let written = unserved(For::Job, async {
        let titled = Author::posts.order_by(Post::title.desc());
        posts().of(titled, 1).chunks(5).statement()
    });
    let written = unqualified(written.await.expect("a statement").text());
    let order = r#" ORDER BY t1."id" ASC LIMIT $"#;
    assert!(written.contains(order), "{written}");
}

#[tokio::test]
async fn a_walk_of_chosen_values_tells_the_key_after_them() {
    let written = unserved(For::Job, async {
        posts()
            .select(Post::title)
            .with(Post::author)
            .chunks(5)
            .statement()
    });
    let written = unqualified(written.await.expect("a statement").text());
    let (chosen, asked) = written.split_once(" FROM ").expect("a table");
    assert!(
        chosen.starts_with(r#"SELECT t1."title", t2."id", "#),
        "{chosen}"
    );
    assert!(chosen.ends_with(r#"t2."deleted_at", t1."id""#), "{chosen}");
    assert!(
        asked.ends_with(r#" ORDER BY t1."id" ASC LIMIT $1::int8"#),
        "{asked}"
    );
}
