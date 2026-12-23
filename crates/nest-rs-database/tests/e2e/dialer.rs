//! Covers `src/dialer.rs`: a boot on a real server is proved, or refused with what to
//! change.

use nest_rs_testing::{url_as, url_on};

use crate::harness::{notes, pool};

#[tokio::test]
async fn a_boot_is_proved_or_refused_with_what_to_change() {
    let database = notes().await;
    pool(database.url()).prove().await.expect("it answers");
    for (url, said) in [
        (
            url_on(database.url(), "nestrs_absent"),
            "has no database named \"nestrs_absent\": create it",
        ),
        (
            format!(
                "{}?sslmode=disable",
                database.url().split('?').next().expect("a URL")
            ),
            "may refuse from this address or without TLS, and drop `sslmode=disable`: database \
             error 28000",
        ),
        (
            url_as(database.url(), "nestrs", "nestrs-e2e-wrong"),
            "check the user and the password it gives: database error 28P01",
        ),
    ] {
        let refused = pool(url).prove().await.expect_err(said);
        let refused = format!("{refused:#}");
        assert!(refused.contains(said), "{refused}");
        assert!(!refused.contains("nestrs-e2e-wrong"), "{refused}");
    }
}
