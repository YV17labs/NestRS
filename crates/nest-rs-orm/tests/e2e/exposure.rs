//! Covers `src/exposure.rs` against the server: what a row embeds is read with it and goes out
//! inside it.

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::Read;
use nest_rs_database::__private::{BelongsTo, HasMany, Timestamp};
use nest_rs_orm::__private::{Expose, Repo, RepoError};
use nest_rs_orm_macros::entity;
use nest_rs_testing::LogCapture;
use serde::Serialize;
use serde_json::{Value, json};

use crate::blog::{For, ability, unit};
use crate::lab::Lab;
use crate::repo_select::reads;

#[entity]
struct Writer {
    #[expose]
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[expose]
    name: String,
    #[expose(nullable)]
    email: String,
    deleted_at: Option<Timestamp>,
}

#[entity]
struct Article {
    #[expose]
    id: i64,
    #[column(tenant)]
    org_id: i64,
    author_id: Option<i64>,
    #[expose(embed)]
    author: BelongsTo<Writer>,
    #[expose]
    title: String,
    #[expose(embed)]
    tags: HasMany<Tag>,
}

#[entity]
struct Tag {
    #[expose]
    id: i64,
    article_id: i64,
    article: BelongsTo<Article>,
    #[expose]
    word: String,
}

#[entity]
struct Remark {
    #[expose]
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[expose]
    body: String,
    article_id: i64,
    #[expose(embed)]
    article: BelongsTo<Article>,
}

/// Of the articles 11 to 14, the author is of another org, deleted, none, and the first's again.
const WRITTEN: &str = "\
CREATE TABLE writer (id bigint PRIMARY KEY, org_id bigint NOT NULL, name text NOT NULL,
    email text NOT NULL, deleted_at timestamptz);
INSERT INTO writer VALUES (1, 1, 'ada', 'ada@example.com', NULL),
    (2, 2, 'bob', 'bob@example.com', NULL), (3, 1, 'eve', 'eve@example.com', now());
CREATE TABLE article (id bigint PRIMARY KEY, org_id bigint NOT NULL, author_id bigint, title text NOT NULL);
INSERT INTO article VALUES (10, 1, 1, 'a'), (11, 1, 2, 'b'), (12, 1, 3, 'c'), (13, 1, NULL, 'd'), (14, 1, 1, 'e');
CREATE TABLE tag (id bigint PRIMARY KEY, article_id bigint NOT NULL, word text NOT NULL);
INSERT INTO tag VALUES (100, 10, 'rust'), (101, 10, 'draft'), (102, 11, 'sql');
CREATE TABLE remark (id bigint PRIMARY KEY, org_id bigint NOT NULL, body text NOT NULL, article_id bigint NOT NULL);
INSERT INTO remark SELECT n * 100, 1, 'on ' || n, n FROM generate_series(10, 14) n";

/// A person of org 1, who reads the name of a writer and no tag of a draft.
fn person() -> For {
    For::Caller(ability(|rules: &mut RowRules<'_>| {
        let mut org = rules.tenant(1);
        org.can(Read, (Article, Remark));
        org.can(Read, Writer).fields(Writer::name);
        rules.can(Read, Tag);
        rules.cannot(Read, Tag).when(Tag::word.eq("draft"));
    }))
}

fn json(row: &impl Serialize) -> Value {
    serde_json::to_value(row).expect("a row its caller reads")
}

#[tokio::test]
async fn an_embedded_row_goes_out_at_any_depth() {
    let mut lab = Lab::new().await;
    lab.execute(WRITTEN).await;
    let logs = LogCapture::install();
    let answered = unit(lab.pool(), person(), async {
        let article = Remark::article.with(Article::author).with(Article::tags);
        let remarks = Repo::<Remark>::scoped(Read)
            .with(article)
            .order_by(Remark::id.asc());
        let remarks: Vec<ExposedRemark> = remarks.all().await?.expose();
        assert_eq!(reads(&logs), 2, "a join, and a statement for the list");
        Ok(json(&remarks))
    });
    let ada = json!({ "id": 1, "name": "ada", "email": null });
    let rust = json!([{ "id": 100, "word": "rust" }]);
    let sql = json!([{ "id": 102, "word": "sql" }]);
    let articles = [
        (10, "a", &ada, &rust),
        (11, "b", &Value::Null, &sql),
        (12, "c", &Value::Null, &json!([])),
        (13, "d", &Value::Null, &json!([])),
        (14, "e", &ada, &json!([])),
    ];
    let remarks = articles.map(|(id, title, author, tags)| {
        let article = json!({ "id": id, "author": author, "title": title, "tags": tags });
        json!({ "id": id * 100, "body": format!("on {id}"), "article": article })
    });
    assert_eq!(answered.await.expect("the remarks"), json!(remarks));
}

/// What a grant does not reach is no less out of reach for having been read past the grants.
#[tokio::test]
async fn an_embedded_row_its_caller_may_not_read_is_absent_however_it_was_read() {
    let mut lab = Lab::new().await;
    lab.execute(WRITTEN).await;
    let of_bob = || async {
        let article = Repo::<Article>::unscoped().filter(Article::id.eq(11));
        let read = article.with(Article::author).with(Article::tags);
        let mut read = read.all().await?;
        let (_, author, _) = read.first().expect("the article");
        assert!(author.is_some(), "the statement read it");
        Ok::<_, RepoError>(json(&read.pop().expose()))
    };
    let caller = unit(lab.pool(), person(), of_bob());
    let job = unit(lab.pool(), For::Job, of_bob());
    let sql = json!([{ "id": 102, "word": "sql" }]);
    let article = |author| json!({ "id": 11, "author": author, "title": "b", "tags": sql });
    assert_eq!(caller.await.expect("one"), article(Value::Null));
    let bob = json!({ "id": 2, "name": "bob", "email": "bob@example.com" });
    assert_eq!(job.await.expect("one"), article(bob));
}

#[tokio::test]
async fn a_row_in_hand_goes_out_once_what_it_embeds_is_read_beside_it() {
    let mut lab = Lab::new().await;
    lab.execute(WRITTEN).await;
    let answered = unit(lab.pool(), person(), async {
        let article = Repo::<Article>::scoped(Read).find_by_id(10).await?;
        let article = article.expect("their own");
        let article = Repo::<Article>::load(article, Article::author).await?;
        let article = Repo::<Article>::load(article, Article::tags).await?;
        Ok(json(&article.expose()))
    });
    let ada = json!({ "id": 1, "name": "ada", "email": null });
    let tags = json!([{ "id": 100, "word": "rust" }]);
    assert_eq!(
        answered.await.expect("one"),
        json!({ "id": 10, "author": ada, "title": "a", "tags": tags })
    );
}
