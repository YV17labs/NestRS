//! Covers `src/repo.rs` and `src/repo_unscoped.rs`: what awaiting them costs their caller.

use nest_rs_authz::Read;
use nest_rs_orm::__private::{Repo, advisory_lock, retry_on_conflict};

use crate::blog::Post;

/// A handler holds the futures it awaits: what a statement takes is on the heap.
#[test]
fn what_a_handler_awaits_is_small() {
    let rows = || Repo::<Post>::scoped(Read);
    let sizes = [
        ("delete", size_of_val(&Repo::<Post>::delete(1))),
        ("soft_delete", size_of_val(&Repo::<Post>::soft_delete(1))),
        ("restore", size_of_val(&Repo::<Post>::restore(1))),
        ("find_by_id", size_of_val(&Repo::<Post>::find_by_id(1))),
        ("all", size_of_val(&Repo::<Post>::all())),
        ("filter, find_by_id", size_of_val(&rows().find_by_id(1))),
        ("filter, one", size_of_val(&rows().one())),
        ("filter, all", size_of_val(&rows().all())),
        ("with, all", size_of_val(&rows().with(Post::author).all())),
        ("filter, chunks", size_of_val(&rows().chunks(5).next())),
        (
            "filter, for_update, all",
            size_of_val(&rows().for_update().all()),
        ),
        (
            "filter, for_update, find_by_id",
            size_of_val(&rows().for_update().find_by_id(1)),
        ),
        ("advisory_lock", size_of_val(&advisory_lock("a"))),
        (
            "retry_on_conflict",
            size_of_val(&retry_on_conflict(|| {
                Repo::<Post>::update(1).set(Post::title, "a").into_future()
            })),
        ),
        ("count", size_of_val(&rows().count().into_future())),
        ("group, all", size_of_val(&rows().group_by(Post::id).all())),
        ("group, one", size_of_val(&rows().group_by(Post::id).one())),
        (
            "load",
            size_of_val(&Repo::<Post>::load(Vec::<Post>::new(), Post::author).into_future()),
        ),
        (
            "update",
            size_of_val(&Repo::<Post>::update(1).set(Post::title, "a").into_future()),
        ),
        (
            "unscoped, delete",
            size_of_val(&Repo::<Post>::unscoped().delete(1)),
        ),
        (
            "unscoped, find_by_id",
            size_of_val(&Repo::<Post>::unscoped().find_by_id(1)),
        ),
    ];
    assert!(sizes.iter().all(|(_, size)| *size <= 256), "{sizes:?}");
}
