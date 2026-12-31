//! Covers `src/repo_aggregate.rs`: what stands as a value reads no more rows than it takes.

use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::condition;

use crate::blog::{Author, For, Post};
use crate::unserved;

#[tokio::test]
async fn whether_there_is_a_row_is_asked_of_one() {
    let asked = unserved(For::Job, async {
        let any = Repo::<Author>::unscoped().exists();
        Repo::<Post>::unscoped()
            .filter(condition!("{any}"))
            .statement()
    });
    let asked = unqualified(asked.await.expect("a statement").text());
    assert!(asked.contains(" LIMIT "), "{asked}");
}
