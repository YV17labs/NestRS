//! What each order writes, and the key that closes it.

use nest_rs_database::__private::{Entity, SqlType, Value};
use nest_rs_orm::__private::{Repo, RepoSelect, unqualified};
use nest_rs_orm_macros::entity;

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Post {
    id: i64,
    title: String,
    votes: Option<i64>,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct PostTag {
    #[column(key)]
    post_id: i64,
    #[column(key)]
    tag: String,
    pinned: bool,
}

/// What `select` writes past the rows of its entity.
fn written<E: Entity>(select: RepoSelect<E>) -> (String, Vec<Value>) {
    let head = Repo::<E>::unscoped().limit(None).statement().unwrap();
    let statement = select.statement().unwrap();
    let past = statement.text().strip_prefix(head.text());
    let past = past.expect("the select of its rows");
    (unqualified(past), statement.values().to_vec())
}

#[test]
fn an_order_says_where_its_nulls_go_and_is_closed_by_the_key() {
    let posts = || Repo::<Post>::unscoped().limit(None);
    let tags = || Repo::<PostTag>::unscoped().limit(None);
    let words = vec![String::from("a")];
    let listed = Value::List(&SqlType::Text, vec![Value::Text("a".into())]);
    for ((text, values), expected, bound) in [
        (written(posts().limit(None)), "", vec![]),
        (
            written(posts().order_by(Post::title.asc())),
            r#" ORDER BY t1."title" ASC, t1."id" ASC"#,
            vec![],
        ),
        (
            written(posts().order_by(Post::title.desc()).limit(3)),
            r#" ORDER BY t1."title" DESC, t1."id" DESC LIMIT $1::int8"#,
            vec![Value::BigInt(3)],
        ),
        (
            written(posts().order_by(Post::id.desc())),
            r#" ORDER BY t1."id" DESC"#,
            vec![],
        ),
        (
            written(
                posts()
                    .order_by(Post::votes.desc().nulls_last())
                    .order_by(Post::title.asc()),
            ),
            r#" ORDER BY t1."votes" DESC NULLS LAST, t1."title" ASC, t1."id" ASC"#,
            vec![],
        ),
        (
            written(posts().order_by(Post::votes.asc().nulls_first())),
            r#" ORDER BY t1."votes" ASC NULLS FIRST, t1."id" ASC"#,
            vec![],
        ),
        (
            written(tags().order_by(PostTag::tag.desc())),
            r#" ORDER BY t1."tag" DESC, t1."post_id" DESC"#,
            vec![],
        ),
        (
            written(posts().order_by(Post::title.in_order_of(["a"]))),
            r#" ORDER BY array_position($1::text[], t1."title") ASC NULLS LAST, t1."id" ASC"#,
            vec![listed.clone()],
        ),
        (
            written(posts().order_by(Post::title.in_order_of(&words))),
            r#" ORDER BY array_position($1::text[], t1."title") ASC NULLS LAST, t1."id" ASC"#,
            vec![listed.clone()],
        ),
        (
            written(posts().order_by(Post::title.ignore_case().in_order_of(["a"]))),
            r#" ORDER BY array_position(ARRAY(SELECT lower(nestrs_v) FROM unnest($1::text[]) WITH ORDINALITY AS nestrs_u (nestrs_v, nestrs_n) ORDER BY nestrs_n), lower(t1."title")) ASC NULLS LAST, t1."id" ASC"#,
            vec![listed],
        ),
    ] {
        assert_eq!((text.as_str(), values), (expected, bound));
    }
}
