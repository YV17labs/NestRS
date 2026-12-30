//! Covers `src/slug.rs`: what can answer no slug is refused before the database is asked.

use nest_rs_orm::__private::{RepoError, resolve_unique_slug};
use nest_rs_orm_macros::entity;

use crate::blog::{Failed, For};
use crate::unserved;

#[expect(dead_code, reason = "no row of it is read without a server")]
#[entity]
struct Badge {
    id: i64,
    #[column(length = 9)]
    code: String,
    name: String,
}

#[tokio::test]
async fn what_leaves_no_slug_is_refused_saying_what_to_change() {
    let short = resolve_unique_slug(Badge::code, "Gold", "badge", None);
    let empty = resolve_unique_slug(Badge::name, "?!", "日本", None);
    for (answer, said) in [
        (
            unserved(For::Job, short).await,
            "`Badge.code` is too short: a slug takes 10 characters at least",
        ),
        (
            unserved(For::Job, empty).await,
            "`Badge.name` gets no slug: neither its text nor its fallback holds an ASCII letter or \
             digit",
        ),
    ] {
        let Err(Failed::Repo(met @ RepoError::Other { .. })) = answer else {
            panic!("not refused: {answer:?}");
        };
        assert_eq!(met.to_string(), said);
    }
}
