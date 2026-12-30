//! What `condition!` and `expression!` write: their texts as they stand between
//! parentheses of their own, a column written and a value bound in each slot.

use nest_rs_core::Secret;
use nest_rs_database::__private::{Expression, SqlType, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{condition, entity, expression};

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Post {
    id: i64,
    title: String,
    votes: Option<i64>,
    token: Secret<String>,
}

const HEAD: &str = r#"SELECT t1."id", t1."title", t1."votes", t1."token" FROM "post" AS t1"#;

struct Typed {
    title: String,
}

#[test]
fn a_literal_stands_between_its_parentheses_and_binds_every_value() {
    let posts = || Repo::<Post>::unscoped().limit(None);
    let typed = Typed {
        title: "Rust".into(),
    };
    let title = Value::Text("Rust".into());
    let ids = vec![1_i64, 2];
    let bound = Value::List(
        &SqlType::BigInt,
        ids.iter().copied().map(Value::BigInt).collect(),
    );
    let (all, few, held) = (&ids, &ids[..], &typed.title);
    let words = vec!["Rust", "orm"];
    let listed = Value::List(
        &SqlType::Text,
        words
            .iter()
            .map(|word| Value::Text((*word).into()))
            .collect(),
    );
    let (each, some, word) = (&words, &words[..], &words[0]);
    let none = None::<i64>;
    let doubled = || -> Expression<Post, i64> { expression!("{Post::votes} * {2_i64}" as i64) };
    for (select, past, values) in [
        (
            posts().filter(condition!("lower({Post::title}) = lower({typed.title})")),
            r#" WHERE (lower(t1."title") = lower(($1::text)))"#,
            vec![title.clone()],
        ),
        (
            posts().filter(condition!("{Post::id} = ANY({ids})")),
            r#" WHERE (t1."id" = ANY(($1::bigint[])))"#,
            vec![bound.clone()],
        ),
        (
            posts().filter(condition!("{Post::id} = ANY({all})")),
            r#" WHERE (t1."id" = ANY(($1::bigint[])))"#,
            vec![bound.clone()],
        ),
        (
            posts().filter(condition!("{Post::id} = ANY({few})")),
            r#" WHERE (t1."id" = ANY(($1::bigint[])))"#,
            vec![bound],
        ),
        (
            posts().filter(condition!("{Post::title} = {held}")),
            r#" WHERE (t1."title" = ($1::text))"#,
            vec![title.clone()],
        ),
        (
            posts().filter(condition!("{Post::title} ILIKE ANY({words})")),
            r#" WHERE (t1."title" ILIKE ANY(($1::text[])))"#,
            vec![listed.clone()],
        ),
        (
            posts().filter(condition!("{Post::title} ILIKE ANY({each})")),
            r#" WHERE (t1."title" ILIKE ANY(($1::text[])))"#,
            vec![listed.clone()],
        ),
        (
            posts().filter(condition!("{Post::title} ILIKE ANY({some})")),
            r#" WHERE (t1."title" ILIKE ANY(($1::text[])))"#,
            vec![listed],
        ),
        (
            posts().filter(condition!("{Post::title} = {word}")),
            r#" WHERE (t1."title" = ($1::text))"#,
            vec![title.clone()],
        ),
        (
            posts().filter(condition!("{Post::votes} IS NOT DISTINCT FROM {none}")),
            r#" WHERE (t1."votes" IS NOT DISTINCT FROM ($1::bigint))"#,
            vec![Value::Null(SqlType::BigInt)],
        ),
        (
            posts().filter(condition!("{Post::votes} IS NOT DISTINCT FROM {&none}")),
            r#" WHERE (t1."votes" IS NOT DISTINCT FROM ($1::bigint))"#,
            vec![Value::Null(SqlType::BigInt)],
        ),
        (
            posts().filter(Post::id.eq(3) | !condition!("{Post::title} ~ {typed.title.as_str()}")),
            r#" WHERE (t1."id" = $1::bigint OR NOT ((t1."title" ~ ($2::text))))"#,
            vec![Value::BigInt(3), title],
        ),
        (
            posts().filter(condition!("length({Post::token}) > 20")),
            r#" WHERE (length(t1."token") > 20)"#,
            vec![],
        ),
        (
            posts().filter(condition!("random() < 0.1")),
            " WHERE (random() < 0.1)",
            vec![],
        ),
        (
            posts()
                .filter(doubled().gt(Post::id))
                .order_by(doubled().desc()),
            r#" WHERE (t1."votes" * ($1::bigint)) > t1."id" ORDER BY (t1."votes" * ($2::bigint)) DESC, t1."id" DESC"#,
            vec![Value::BigInt(2), Value::BigInt(2)],
        ),
        (
            posts().filter(
                expression!("trim({Post::title})" as String)
                    .ignore_case()
                    .eq("a"),
            ),
            r#" WHERE lower((trim(t1."title"))) = lower($1::text)"#,
            vec![Value::Text("a".into())],
        ),
    ] {
        let statement = select.statement().unwrap();
        assert_eq!(unqualified(statement.text()), format!("{HEAD}{past}"));
        assert_eq!(statement.values(), values);
    }
    // What a slot held is still the caller's.
    assert_eq!((ids.len(), typed.title.len()), (2, 4));
}
