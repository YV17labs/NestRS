//! What a place in a document answers, whatever stands there.

use nest_rs_database::__private::{Condition, Json, Select};
use nest_rs_orm_macros::entity;

use crate::harness::{empty, execute, pool};

#[expect(dead_code, reason = "its rows are told apart by their id")]
#[entity]
struct Account {
    id: i64,
    preferences: Option<Json<serde_json::Value>>,
}

#[tokio::test]
async fn a_path_asks_a_document_and_another_shape_answers_nothing() {
    let database = empty().await;
    execute(
        &database,
        r#"CREATE TABLE account (id bigint PRIMARY KEY, preferences jsonb);
         INSERT INTO account VALUES
             (1, '{"theme":"dark","retries":4,"languages":["fr","en"],"notifications":{"email":true}}'),
             (2, '{"theme":"light","retries":10.0,"languages":[]}'),
             (3, '{"theme":["dark"],"retries":[9],"languages":"fr"}'),
             (4, '{}'),
             (5, NULL),
             (6, '["theme"]'),
             (7, '"theme"')"#,
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let path = |keys| Account::preferences.path(keys);
    let conditions: Vec<(Condition<Account>, &[i64])> = vec![
        (path("theme").eq("dark"), &[1]),
        (path("notifications.email").eq(true), &[1]),
        (path("retries").eq(10), &[2]),
        (path("retries").gt(4), &[2]),
        (path("retries").gte(4), &[1, 2]),
        (path("retries").lt(10), &[1]),
        (path("retries").lte(10.0), &[1, 2]),
        (path("languages").contains("fr"), &[1]),
        (path("languages").len().eq(0), &[2]),
        (path("languages").len().gt(1), &[1]),
        (path("languages").len().is_null(), &[3, 4, 5, 6, 7]),
        (Account::preferences.has_key("theme"), &[1, 2, 3]),
        // A null document holds nothing, which is an answer.
        (!path("theme").eq("dark"), &[2, 3, 4, 5, 6, 7]),
        (!path("retries").gt(4), &[1, 3, 4, 5, 6, 7]),
        (!path("languages").contains("fr"), &[2, 3, 4, 5, 6, 7]),
        (!Account::preferences.has_key("theme"), &[4, 5, 6, 7]),
    ];
    for (place, (condition, ids)) in conditions.into_iter().enumerate() {
        let kept = Select::unscoped().filter(condition);
        let kept = kept.order_by(Account::id.asc()).all(&mut lease).await;
        let kept = kept.expect("it reads");
        let kept: Vec<i64> = kept.iter().map(|account| account.id).collect();
        assert_eq!(kept, ids, "condition {place}");
    }
}
