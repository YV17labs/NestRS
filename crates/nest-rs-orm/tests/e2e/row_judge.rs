//! Covers `RowJudge` against the server: a reply says of a row what the statement reading it does.

use std::collections::BTreeSet;
use std::fmt::Debug;

use nest_rs_authz::__private::{RowJudge, RowRules};
use nest_rs_authz::{Manage, Read};
use nest_rs_core::__private::as_pushed;
use nest_rs_database::__private::Entity;
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::condition;

use crate::BLOG;
use crate::blog::{Author, Comment, For, Post, PostStatus, ability, unit};
use crate::lab::Lab;

/// Whether a reply shows `row` at all to the caller running this.
fn shown<E: Entity>(row: &E) -> bool {
    let key = E::info().columns[E::info().key[0]].name;
    RowJudge::installed()
        .judge(row)
        .shows(E::info(), key.field())
}

/// Of the live rows of either org, those `read` found that a reply refuses, those a push shows and it
/// did not find, and, where the rows decide each rule, those a reply shows and it did not find.
async fn compared<E>(of: &str, decided: bool, id: fn(&E) -> i64) -> Result<(), RepoError>
where
    E: Entity + Debug,
{
    let every = Repo::<E>::unscoped().limit(None).all().await?;
    let found = Repo::<E>::scoped(Read).limit(None).all().await?;
    let found: BTreeSet<i64> = found.iter().map(id).collect();
    for row in &every {
        let (found, shown, pushed) = (
            found.contains(&id(row)),
            shown(row),
            as_pushed(|| shown(row)),
        );
        assert!(shown || !found, "{of}: a row read is refused: {row:?}");
        assert!(
            found || !pushed,
            "{of}: a row out of reach is pushed: {row:?}"
        );
        if decided {
            assert_eq!((shown, pushed), (found, found), "{of}: {row:?}");
        }
    }
    Ok(())
}

type Rules = fn(&mut RowRules<'_>);

/// What people may read, each beside whether a row decides it alone.
const POLICIES: &[(&str, bool, Rules)] = &[
    ("nothing", true, |_| {}),
    ("everything", true, |rules| {
        rules.can(Read, (Author, Post, Comment))
    }),
    ("their org", true, |rules| {
        rules.tenant(1).can(Manage, (Author, Post, Comment));
    }),
    ("two grants and a denial", true, |rules| {
        rules.tenant(1).can(Read, (Author, Post, Comment));
        rules.can(Read, Post).when(Post::author_id.eq(3));
        // It drops those of no one too, which it leaves unknown.
        rules.cannot(Manage, Post).when(Post::author_id.eq(5));
    }),
    ("lists and nulls", true, |rules| {
        rules
            .can(Read, Post)
            .when(Post::author_id.is_in([1, 3]) | Post::author_id.is_null() | Post::id.gt(240));
        rules.can(Read, Author).when(!Author::id.is_in([1, 2]));
        let answers = Comment::reply_to.not_in(Vec::<i64>::new()) & Comment::post_id.lte(200);
        rules.can(Read, Comment).when(answers);
        rules.cannot(Read, Author).when(Author::banned.eq(true));
        rules
            .cannot(Read, Post)
            .when(Post::status.ne(PostStatus::Draft));
    }),
    ("a relation", false, |rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Read, Post)
            .when(Post::author.has(Author::banned.eq(false)));
        org.can(Read, Comment)
            .when(Comment::post.has(Post::author_id.ne(1)));
    }),
    ("a denial by a relation", false, |rules| {
        rules.can(Read, (Author, Post, Comment));
        rules
            .cannot(Read, Post)
            .when(Post::author.has(Author::banned.eq(true)));
        rules.cannot(Read, Author).when(Author::posts.exists());
    }),
    ("a text and an order of texts", false, |rules| {
        rules
            .can(Read, Post)
            .when(condition!("{Post::id} % 20 = 0"));
        rules.can(Read, Post).when(Post::author_id.eq(1));
        rules.can(Read, Author).when(Author::name.gt("b"));
        rules
            .can(Read, Comment)
            .when(Comment::body.starts_with("s"));
    }),
];

#[tokio::test]
async fn a_judgement_is_what_the_filter_says() {
    let lab = Lab::holding(BLOG).await;
    for &(of, decided, rules) in POLICIES {
        let read = unit(lab.pool(), For::Caller(ability(rules)), async {
            compared::<Author>(of, decided, |it| it.id).await?;
            compared::<Post>(of, decided, |it| it.id).await?;
            compared::<Comment>(of, decided, |it| it.id).await
        });
        read.await.expect("the rows of either org");
    }
}
