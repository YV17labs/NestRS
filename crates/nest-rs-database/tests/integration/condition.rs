//! What each condition writes, always one operand, and the values bound beside it.

use nest_rs_authz::Read;
use nest_rs_core::Secret;
use nest_rs_database::__private::{
    Compared, Condition, Date, Entity, Expr, SqlType, Timestamp, Value,
};
use nest_rs_orm::__private::{Repo, RepoAggregate, RepoSelect, unqualified};
use nest_rs_orm_macros::entity;
use nest_rs_testing::__private::{assert_linear, thread_cpu_time};

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Post {
    id: i64,
    title: String,
    slug: Option<String>,
    votes: i64,
    likes: Option<i64>,
    token: Secret<String>,
    labels: Vec<String>,
    notes: Option<Vec<String>>,
    digest: Vec<u8>,
    #[column(generated = virtual)]
    score: i64,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Comment {
    id: i64,
    written_at: Timestamp,
    deleted_at: Option<Timestamp>,
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn texts(values: &[&str]) -> Value {
    Value::List(
        &SqlType::Text,
        values.iter().map(|value| text(value)).collect(),
    )
}

/// What a select filtered by each of `conditions` writes past its live rows.
fn written<E: Entity>(conditions: impl IntoIterator<Item = Condition<E>>) -> (String, Vec<Value>) {
    let all = Repo::<E>::unscoped().limit(None);
    let select = conditions.into_iter().fold(all, RepoSelect::filter);
    let statement = select.statement().unwrap();
    let head = Repo::<E>::unscoped().limit(None).statement().unwrap();
    let past = statement.text().strip_prefix(head.text());
    let past = past.expect("the select of its live rows");
    (unqualified(past), statement.values().to_vec())
}

/// A filter that a request leaves out is no filter, and those beside it stand.
#[test]
fn a_filter_that_is_none_keeps_every_row() {
    let sent = |select: RepoSelect<Post>| {
        let statement = select.statement().unwrap();
        (statement.text().to_owned(), statement.values().to_vec())
    };
    let titled = |title: Option<&'static str>| title.map(|title| Post::title.eq(title));
    let posts = || Repo::<Post>::unscoped().limit(None);
    assert_eq!(sent(posts().filter(titled(None))), sent(posts()));
    assert_eq!(
        sent(Repo::unscoped().filter(titled(None)).limit(None)),
        sent(posts())
    );
    let of_rust = sent(posts().filter(Post::title.eq("rust")));
    assert_eq!(sent(posts().filter(titled(Some("rust")))), of_rust);
    assert_eq!(
        sent(posts().filter(titled(None)).filter(titled(Some("rust")))),
        of_rust
    );
    // Nor is it one of a select inside another, which every row then answers.
    let within = |of: RepoSelect<Post>| sent(posts().filter(Post::id.not_in(of.select(Post::id))));
    assert_eq!(within(posts().filter(titled(None))), within(posts()));
}

/// The server would fail on the texts it follows up to there, and on them alone.
#[test]
fn a_pattern_ending_with_an_escape_of_nothing_is_refused() {
    for (pattern, taken) in [
        (r"a\\", true),
        (r"a\", false),
        (r"\\\", false),
        ("a%", true),
    ] {
        for asked in [Post::title.like(pattern), Post::title.ilike(pattern)] {
            let (_, values) = written([asked]);
            let refused = matches!(values[0], Value::Refused(SqlType::Text, _));
            assert_eq!(refused, !taken, "{pattern}");
        }
    }
}

#[test]
fn a_condition_is_one_operand_and_every_value_is_bound() {
    let one = Value::BigInt(1);
    let two = Value::BigInt(2);
    let ones = Value::List(&SqlType::BigInt, vec![one.clone()]);
    for (condition, operand, values) in [
        (
            Post::votes.eq(1),
            r#"t1."votes" = $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::votes.ne(1),
            r#"t1."votes" <> $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::votes.gt(1),
            r#"t1."votes" > $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::votes.gte(1),
            r#"t1."votes" >= $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::votes.lt(1),
            r#"t1."votes" < $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::likes.lte(1),
            r#"t1."likes" <= $1::int8"#,
            vec![one.clone()],
        ),
        (
            Post::likes.is_distinct_from(1),
            r#"(t1."likes" = $1::int8 OR (t1."likes" IS NULL AND $2::int8 IS NULL)) IS NOT TRUE"#,
            vec![one.clone(), one.clone()],
        ),
        (
            Post::title.eq("a"),
            r#"t1."title" = $1::text"#,
            vec![text("a")],
        ),
        (
            Post::slug.eq(String::from("a")),
            r#"t1."slug" = $1::text"#,
            vec![text("a")],
        ),
        (
            Post::token.eq(Secret::from("a")),
            r#"t1."token" = $1::text"#,
            vec![text("a")],
        ),
        (
            Post::votes.gt(Post::likes),
            r#"t1."votes" > t1."likes""#,
            vec![],
        ),
        (
            Post::score.gt(Post::votes),
            r#"t1."score" > t1."votes""#,
            vec![],
        ),
        (
            Post::votes.lt(Post::score),
            r#"t1."votes" < t1."score""#,
            vec![],
        ),
        (Post::slug.is_null(), r#"t1."slug" IS NULL"#, vec![]),
        (Post::slug.is_not_null(), r#"t1."slug" IS NOT NULL"#, vec![]),
        (
            Post::votes.is_in([1]),
            r#"t1."votes" = ANY($1::int8[])"#,
            vec![ones.clone()],
        ),
        (
            Post::votes.not_in(vec![1]),
            r#"NOT (t1."votes" = ANY($1::int8[]))"#,
            vec![ones],
        ),
        (
            Post::votes.within(1..2),
            r#"(t1."votes" >= $1::int8 AND t1."votes" < $2::int8)"#,
            vec![one.clone(), two.clone()],
        ),
        (
            Post::votes.within(..=2),
            r#"t1."votes" <= $1::int8"#,
            vec![two.clone()],
        ),
        (
            Post::title.contains("100%_\\"),
            r#"t1."title" ~~ $1::text"#,
            vec![text(r"%100\%\_\\%")],
        ),
        (
            Post::slug.starts_with("a_"),
            r#"t1."slug" ~~ $1::text"#,
            vec![text(r"a\_%")],
        ),
        (
            Post::title.ends_with("a"),
            r#"t1."title" ~~ $1::text"#,
            vec![text("%a")],
        ),
        (
            Post::title.like("a_%"),
            r#"t1."title" ~~ $1::text"#,
            vec![text("a_%")],
        ),
        (
            Post::title.ilike("a%"),
            r#"t1."title" ~~* $1::text"#,
            vec![text("a%")],
        ),
        (
            Post::title.ignore_case().eq("A"),
            r#"lower(t1."title") = lower($1::text)"#,
            vec![text("A")],
        ),
        (
            Post::title.eq(Post::slug.ignore_case().ignore_case()),
            r#"lower(t1."title") = lower(t1."slug")"#,
            vec![],
        ),
        (
            Post::title.ignore_case().is_in(["A", "b"]),
            r#"lower(t1."title") = ANY(ARRAY(SELECT lower(nestrs_v) FROM unnest($1::text[]) WITH ORDINALITY AS nestrs_u (nestrs_v, nestrs_n) ORDER BY nestrs_n))"#,
            vec![texts(&["A", "b"])],
        ),
        (
            Post::votes.eq(1) & Post::votes.eq(2) & Post::slug.is_null(),
            r#"(t1."votes" = $1::int8 AND t1."votes" = $2::int8 AND t1."slug" IS NULL)"#,
            vec![one.clone(), two.clone()],
        ),
        (
            Post::votes.eq(1) | Post::votes.eq(2) & Post::slug.is_null() | Condition::never(),
            r#"(t1."votes" = $1::int8 OR (t1."votes" = $2::int8 AND t1."slug" IS NULL))"#,
            vec![one.clone(), two.clone()],
        ),
        (
            !(Post::votes.eq(1) | Post::votes.eq(2)),
            r#"NOT ((t1."votes" = $1::int8 OR t1."votes" = $2::int8))"#,
            vec![one, two],
        ),
        (!Post::slug.is_null(), r#"NOT (t1."slug" IS NULL)"#, vec![]),
        (Condition::always(), "TRUE", vec![]),
        (Condition::never(), "FALSE", vec![]),
        (
            Condition::always() & Post::slug.is_null(),
            r#"t1."slug" IS NULL"#,
            vec![],
        ),
    ] {
        assert_eq!(written([condition]), (format!(" WHERE {operand}"), values));
    }
}

#[test]
fn an_array_is_asked_what_it_holds_and_every_item_is_bound() {
    let owned = vec![String::from("a")];
    let one = || vec![texts(&["a"])];
    let equal = r#"t1."labels" = $1::text[]"#;
    for (condition, operand, values) in [
        (
            Post::labels.contains("a"),
            r#"(t1."labels" @> ($1::text[]))"#,
            one(),
        ),
        (
            Post::labels.contains_all(["a", "b"]),
            r#"(t1."labels" @> ($1::text[]))"#,
            vec![texts(&["a", "b"])],
        ),
        (
            Post::notes.overlaps(["a"]),
            r#"(t1."notes" && ($1::text[]))"#,
            one(),
        ),
        (
            Post::labels.len().gt(1),
            r#"(cardinality(t1."labels")) > $1::int4"#,
            vec![Value::Int(1)],
        ),
        (
            Post::notes.len().is_null(),
            r#"(cardinality(t1."notes")) IS NULL"#,
            vec![],
        ),
        (Post::labels.eq(vec!["a"]), equal, one()),
        (Post::labels.eq(&owned), equal, one()),
        (Post::labels.eq(&owned[..]), equal, one()),
        (
            Post::notes.is_distinct_from(Post::labels),
            r#"(t1."notes" = t1."labels" OR (t1."notes" IS NULL AND t1."labels" IS NULL)) IS NOT TRUE"#,
            vec![],
        ),
    ] {
        assert_eq!(written([condition]), (format!(" WHERE {operand}"), values));
    }
}

#[test]
fn an_instant_falls_on_a_day_of_a_zone() {
    let date: Date = "2026-12-24".parse().expect("a date");
    // A row may fail it, so a deleted one is not asked.
    let shielded =
        |asks: &str| format!(r#" AND CASE WHEN t1."deleted_at" IS NULL THEN {asks} END"#);
    let (text, values) = written([Comment::written_at.date_in("Europe/Paris").eq(date)]);
    assert_eq!(
        text,
        shielded(r#"((t1."written_at" AT TIME ZONE ($1::text))::date) = $2::date"#)
    );
    assert_eq!(values, [self::text("Europe/Paris"), Value::Date(date)]);
    let (text, _) = written([Comment::deleted_at.date_in("UTC").is_null()]);
    assert_eq!(
        text,
        shielded(r#"((t1."deleted_at" AT TIME ZONE ($1::text))::date) IS NULL"#)
    );
}

/// What a server reads otherwise than the zones a [`Day`] is counted in: an offset, whose
/// sign it inverts, and an abbreviation, which has no summer.
///
/// [`Day`]: nest_rs_database::__private::Day
#[test]
fn a_zone_is_one_name_wherever_it_is_given() {
    let date: Date = "2026-06-15".parse().expect("a date");
    for zone in [
        "+02:00",
        "GMT+02:00",
        "UTC+2",
        "Foo+2",
        "BST",
        "CET",
        "EST5EDT",
        "Mars/Phobos",
        "",
    ] {
        let refused = date.in_zone(zone).expect_err(zone).to_string();
        assert!(zone.is_empty() || !refused.contains(zone), "{refused}");
        let (_, values) = written([Comment::written_at.date_in(zone).eq(date)]);
        assert!(
            matches!(values[0], Value::Refused(SqlType::Text, _)),
            "{zone} is sent"
        );
    }
    for zone in [
        "Europe/Paris",
        "america/argentina/ushuaia",
        "Etc/GMT+5",
        "UTC",
    ] {
        assert!(date.in_zone(zone).is_ok(), "{zone}");
        let (_, values) = written([Comment::written_at.date_in(zone).eq(date)]);
        assert_eq!(values[0], text(zone));
    }
}

#[test]
fn several_filters_are_each_met_beside_the_live_rows() {
    let of = |held: i64| Post::votes.eq(held) | Post::likes.eq(held);
    let (text, values) = written([of(1), of(2)]);
    assert_eq!(
        text,
        r#" WHERE (t1."votes" = $1::int8 OR t1."likes" = $2::int8) AND (t1."votes" = $3::int8 OR t1."likes" = $4::int8)"#
    );
    assert_eq!(values, [1, 1, 2, 2].map(Value::BigInt));

    let live = Comment::id.eq(1) | Comment::id.eq(2);
    let (text, _) = written([live, Condition::never()]);
    assert_eq!(
        text,
        r#" AND (t1."id" = $1::int8 OR t1."id" = $2::int8) AND FALSE"#
    );
}

#[test]
fn a_value_is_given_owned_or_borrowed() {
    let typed = (
        String::from("a"),
        1_i64,
        Secret::from("a"),
        vec![String::from("a"), String::from("b")],
    );
    let (title, votes, token, titles) = &typed;
    let words: &[&str] = &["a", "b"];
    let word: &&str = &words[0];
    let many: &[i64] = &[1, 2];
    let bytes: &[u8] = &[0, 255];
    for (borrowed, owned) in [
        (Post::title.eq(title), Post::title.eq("a")),
        (Post::title.eq(word), Post::title.eq("a")),
        (Post::votes.gt(votes), Post::votes.gt(1)),
        (Post::token.eq(token), Post::token.eq(Secret::from("a"))),
        (Post::title.contains(title), Post::title.contains("a")),
        (Post::title.is_in(titles), Post::title.is_in(["a", "b"])),
        (Post::title.is_in(words), Post::title.is_in(["a", "b"])),
        (Post::votes.not_in(many), Post::votes.not_in([1, 2])),
        (Post::digest.eq(bytes), Post::digest.eq(vec![0, 255])),
        (
            Post::digest.is_in([bytes]),
            Post::digest.is_in([&bytes.to_vec()]),
        ),
        (Post::votes.within(votes..), Post::votes.within(1..)),
        (
            Post::title.within(title..=title),
            Post::title.within("a"..="a"),
        ),
        (Post::title.within(..word), Post::title.within(.."a")),
        (
            Post::title.within(..=String::from("a")),
            Post::title.within(..=word),
        ),
        (
            Post::title.within(title..&titles[1]),
            Post::title.within("a".."b"),
        ),
    ] {
        assert_eq!(written([borrowed]), written([owned]));
    }
}

#[test]
fn a_condition_said_in_thousands_of_calls_costs_no_more_for_each() {
    let cost = |calls| {
        let each = || (0_i64..).take(calls).map(|id| Post::id.eq(id));
        let began = thread_cpu_time();
        let any = each().fold(Condition::never(), |held, one| held | one);
        let all = each().fold(Condition::always(), |held, one| held & one);
        let cost = thread_cpu_time() - began;
        drop((any, all));
        cost
    };
    assert_linear(4_096, cost);
}

/// Which plan a server takes of it no answer tells: it joins an `EXISTS`, and an `= ANY`.
#[test]
fn a_select_in_a_condition_is_written_as_a_server_joins_it() {
    let written = |select: RepoSelect<Post>| {
        let statement = select.statement().unwrap();
        let text = unqualified(statement.text());
        let (_, asked) = text.split_once(" WHERE ").expect("a condition");
        asked.to_owned()
    };
    let posts = || Repo::<Post>::unscoped().limit(None);
    let voted = || posts().filter(Post::votes.gt(1));
    let [key, null] = [r#"t1."id""#, r#"t1."likes""#];
    let exists = |held: &str| {
        format!(
            r#"EXISTS (SELECT 1 FROM (SELECT t3."id" FROM "post" AS t3 WHERE t3."votes" > $1::int8) AS t2 (nestrs_v) WHERE t2."nestrs_v" = {held})"#
        )
    };
    let is_in = written(posts().filter(Post::id.is_in(voted().select(Post::id))));
    assert_eq!(is_in, exists(key));
    let not_in = written(posts().filter(Post::id.not_in(voted().select(Post::id))));
    assert_eq!(not_in, format!("NOT ({})", exists(key)));
    let is_in = written(posts().filter(Post::likes.is_in(voted().select(Post::id))));
    let any = r#"t1."likes" = ANY (SELECT t2."nestrs_v" FROM (SELECT t3."id" FROM "post" AS t3 WHERE t3."votes" > $1::int8) AS t2 (nestrs_v) WHERE t2."nestrs_v" IS NOT NULL)"#;
    assert_eq!(is_in, any);
    let none = |exists: String| {
        let several = r#"EXISTS (SELECT 1 FROM (SELECT t5."id" FROM "post" AS t5 WHERE t5."votes" > $2::int8) AS t4 (nestrs_v) WHERE t4."nestrs_v" IS NOT NULL)"#;
        format!(r#"(NOT ({exists}) AND (t1."likes" IS NOT NULL OR NOT ({several}) OR NULL))"#)
    };
    let not_in = written(posts().filter(Post::likes.not_in(voted().select(Post::id))));
    assert_eq!(not_in, none(exists(null)));

    // Joined to nothing, an `ANY` is every value read for each row, past what the server hashes.
    let held = posts().filter(Post::likes.is_in(voted().select(Post::id)));
    let held = unqualified(held.for_update().statement().unwrap().text());
    let (_, held) = held.split_once(" WHERE ").expect("a condition");
    let asked = none(format!("{} IS TRUE", exists(null)));
    assert_eq!(
        held,
        format!(r#"NOT {asked} ORDER BY t1."id" ASC FOR NO KEY UPDATE"#)
    );

    // An order is written where a bound follows it, and nowhere else.
    let last = || voted().order_by(Post::votes.desc());
    let every = written(posts().filter(Post::id.is_in(last().select(Post::id))));
    assert_eq!(every, exists(key));
    let few = written(posts().filter(Post::id.is_in(last().limit(2).select(Post::id))));
    assert!(
        few.contains(r#" ORDER BY t3."votes" DESC, t3."id" DESC LIMIT "#),
        "{few}"
    );
    // What may fail is computed of the rows it keeps alone, and asked of the rows its statement does.
    let failing = Comment::id.is_in(voted().select(Post::score));
    let failing = Repo::<Comment>::unscoped().limit(None).filter(failing);
    let failing = unqualified(failing.statement().unwrap().text());
    let shield = r#"CASE WHEN t1."deleted_at" IS NULL THEN EXISTS (SELECT 1 FROM ("#;
    assert!(failing.contains(shield), "{failing}");
    let fence = r#" > $1::int8 OFFSET 0) AS t2 (nestrs_v)"#;
    assert!(failing.contains(fence), "{failing}");
}

/// A value a group is told by stands for one that is the same: of the same rows, by the same caller.
#[test]
fn two_selects_are_one_where_their_caller_is() {
    let of = |posts: RepoSelect<Post>| {
        let last = posts.aggregate(Post::id.max());
        <RepoAggregate<Option<i64>> as Compared<Post, i64>>::compared(last)
    };
    let own = Repo::<Post>::scoped(Read);
    let every = || Repo::<Post>::unscoped().limit(None);
    assert!(of(every()) == of(every()));
    assert!(of(every()) != of(own.clone()));
    assert!(of(every()) != of(every().filter(Post::votes.gt(1))));
    let last: Expr = Compared::<Post, i64>::compared(own.aggregate(Post::id.max()));
    assert!(last.clone() == last);
}
