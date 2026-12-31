//! Covers `nest-rs-database`'s `src/link.rs`: what links a row to others, and erases links.

use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_database::__private::{BelongsTo, BelongsToMany, Condition, Link};
use nest_rs_orm::__private::{Insertion, Repo, RepoError};
use nest_rs_orm_macros::entity;

use crate::BLOG;
use crate::blog::{
    Author, Failed, For, Post, PostTag, TAGS, Tag, ability, forbidden, unit, unknown,
};
use crate::lab::Lab;
use crate::projects::{Membership, PROJECTS, Person, Project, Seat};
use crate::retry::lab_with;

/// Who links any post of org 1 to any tag of it.
pub(crate) fn editor() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Author, Post, Tag, PostTag));
        org.can((Create, Update, Delete), PostTag);
    }))
}

/// Who reads each link of org 1, and makes, changes and erases those that are not pinned.
pub(crate) fn unpinner() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Post, Tag, PostTag));
        org.can((Create, Update, Delete), PostTag)
            .when(PostTag::pinned.eq(false));
    }))
}

/// The links of a post as its table holds them: the tag, its place, whether it is pinned, whose it is and
/// whether it is deleted.
pub(crate) async fn held(lab: &mut Lab, post: i64) -> Vec<(i64, i64, bool, i64, bool)> {
    lab.rows(&format!(
        "SELECT tag_id, position, pinned, org_id, deleted_at IS NOT NULL FROM post_tag WHERE post_id = {post} ORDER BY tag_id"
    ))
    .await
}

pub(crate) fn tags(links: &[PostTag]) -> Vec<(i64, i64)> {
    links
        .iter()
        .map(|link| (link.tag_id, link.position))
        .collect()
}

pub(crate) fn refused<T>(answer: Result<T, Failed>) -> String {
    match answer.map(drop) {
        Err(Failed::Repo(met)) => met.to_string(),
        other => panic!("a refusal: {other:?}"),
    }
}

pub(crate) const ALONE: &str = "a relation is written through where it holds the other columns of its links' key to one value \
                     each, and asks nothing more: this one is read alone, link by one that asks nothing";

#[tokio::test]
async fn a_row_is_linked_to_others_and_one_linked_already_stands_as_it_is() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100; INSERT INTO post_tag VALUES (100, 1, 1, 40, true, NULL)").await;
    let made = unit(lab.pool(), editor(), async {
        let place = |tag, at| Link::to(tag).set(PostTag::position, at);
        let links = [
            place(3, 7),
            place(1, 8),
            place(2, 9).set(PostTag::pinned, true),
            place(3, 10),
        ];
        Repo::attach(Post::tags, 100, links).await
    });
    let made = made.await.expect("links");
    let told = made.iter().map(|link| match link {
        Insertion::New(link) => (
            true,
            link.post_id,
            link.tag_id,
            link.position,
            link.pinned,
            link.org_id,
        ),
        Insertion::Existing(link) => (
            false,
            link.post_id,
            link.tag_id,
            link.position,
            link.pinned,
            link.org_id,
        ),
    });
    assert_eq!(
        told.collect::<Vec<_>>(),
        [
            (true, 100, 3, 7, false, 1),
            (false, 100, 1, 40, true, 1),
            (true, 100, 2, 9, true, 1),
            (false, 100, 3, 7, false, 1)
        ]
    );
    assert_eq!(
        held(&mut lab, 100).await,
        [
            (1, 40, true, 1, false),
            (2, 9, true, 1, false),
            (3, 7, false, 1, false)
        ]
    );
    // From the other side, and none at all.
    let made = unit(lab.pool(), editor(), async {
        assert!(
            Repo::attach(Tag::posts, 4, Vec::<i64>::new())
                .await?
                .is_empty()
        );
        Repo::attach(Tag::posts, 4, [Link::to(100).set(PostTag::position, 1)]).await
    });
    assert_eq!(made.await.expect("a link").len(), 1);
    assert_eq!(held(&mut lab, 100).await.len(), 4);
}

/// The tag 5 is deleted, 7 is of another org, and 99 is not there; the post 111 is deleted, and 210 of
/// another org.
#[tokio::test]
async fn both_ends_are_rows_their_writer_may_read() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag").await;
    let link = |tag| Link::to(tag).set(PostTag::position, 0);
    for tag in [5, 7, 99] {
        let met = unit(lab.pool(), editor(), async {
            let met = Repo::attach(Post::tags, 100, [link(1), link(tag)]).await;
            let Err(RepoError::UnknownReference { row, .. }) = &met else {
                panic!("a key out of reach");
            };
            assert_eq!(*row, Some(1));
            assert_eq!(unknown(met), ["tag_id"]);
            Err::<(), _>(RepoError::NotFound)
        });
        assert!(met.await.is_err());
    }
    for post in [111, 210, 999] {
        let met = unit(lab.pool(), editor(), async {
            assert_eq!(
                unknown(Repo::attach(Post::tags, post, [link(1)]).await),
                ["post_id"]
            );
            Err::<(), _>(RepoError::NotFound)
        });
        assert!(met.await.is_err());
    }
    assert!(
        lab.rows::<(i64,)>("SELECT post_id FROM post_tag")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn what_a_link_says_is_held_to_its_writers_grants() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100; INSERT INTO post_tag VALUES (100, 1, 1, 0, true, NULL), (100, 2, 1, 1, false, NULL)").await;
    let place = |tag, at| Link::to(tag).set(PostTag::position, at);
    let pinned = unit(lab.pool(), unpinner(), async {
        assert_eq!(
            forbidden(
                Repo::attach(Post::tags, 100, [place(3, 0).set(PostTag::pinned, true)]).await
            ),
            ["pinned"]
        );
        Err::<(), _>(RepoError::NotFound)
    });
    assert!(pinned.await.is_err());
    // Those they may erase, and no other.
    let left = unit(lab.pool(), unpinner(), async {
        assert_eq!(Repo::detach(Post::tags, 100, [1, 2]).await?, 1);
        Ok(())
    });
    left.await.expect("unlinked");
    assert_eq!(held(&mut lab, 100).await, [(1, 0, true, 1, false)]);
    // The first in the order asked for, and not in that of their key.
    lab.execute(
        "INSERT INTO post_tag VALUES (100, 2, 1, 1, false, NULL), (100, 3, 1, 2, false, NULL)",
    )
    .await;
    let last = unit(lab.pool(), unpinner(), async {
        let last = Repo::detach(Post::tags, 100, [2, 3]).order_by(PostTag::position.desc());
        last.limit(1).await
    });
    assert_eq!(last.await.expect("unlinked"), 1);
    assert_eq!(
        held(&mut lab, 100).await,
        [(1, 0, true, 1, false), (2, 1, false, 1, false)]
    );
    // No grant to make one at all.
    let reader = For::Caller(ability(|rules| {
        rules.tenant(1).can(Read, (Post, Tag, PostTag));
    }));
    let left = unit(lab.pool(), reader, async {
        assert_eq!(Repo::detach(Post::tags, 100, [1]).await?, 0);
        Ok(())
    });
    left.await.expect("nothing to erase");
}

/// A link deleted since holds the pair's key: it is erased with the live one, and stops one made anew.
#[tokio::test]
async fn a_deleted_link_is_erased_and_holds_its_pair_until_then() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100; INSERT INTO post_tag VALUES (100, 1, 1, 0, true, now())").await;
    let link = || [Link::to(1).set(PostTag::position, 0)];
    let met = unit(lab.pool(), editor(), async {
        Repo::attach(Post::tags, 100, link()).await
    });
    assert!(matches!(
        met.await,
        Err(Failed::Repo(RepoError::UniqueViolation(_)))
    ));
    let made = unit(lab.pool(), editor(), async {
        assert_eq!(Repo::detach(Post::tags, 100, [1]).await?, 1);
        Repo::attach(Post::tags, 100, link()).await
    });
    assert_eq!(made.await.expect("a link").len(), 1);
    assert_eq!(held(&mut lab, 100).await, [(1, 0, false, 1, false)]);
}

/// Its snapshot shows the link erased since beside the one it makes: neither is answered for the other.
#[tokio::test]
async fn a_link_erased_since_a_unit_began_is_a_race_to_who_makes_it_twice() {
    let mut lab = lab_with("default_transaction_isolation = 'repeatable read'").await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 3, 1, 0, false, NULL)")
        .await;
    let met = unit(lab.pool(), editor(), async {
        assert_eq!(Repo::<PostTag>::scoped(Read).count().await?, 1);
        lab.execute("DELETE FROM post_tag").await;
        let links = [3, 3].map(|tag| Link::to(tag).set(PostTag::position, 0));
        Repo::attach(Post::tags, 100, links).await
    });
    let met = met.await;
    let lost = matches!(met, Err(Failed::Repo(RepoError::SerializationFailure(_))));
    assert!(lost, "{met:?}");
}

#[tokio::test]
async fn a_link_that_holds_more_says_it() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag").await;
    let met = unit(lab.pool(), editor(), async {
        Repo::attach(Post::tags, 100, [1]).await
    });
    assert_eq!(
        refused(met.await),
        "rows[0]: `PostTag.position` is not written: each link holds it: say it, `Link::to(id).set(PostTag::position, 1)`"
    );
}

/// A link its writer does not read is erased as little as one of a row they do not see, at either end, and
/// the number told says nothing of it.
#[tokio::test]
async fn a_link_is_erased_where_its_writer_reads_the_row_at_either_end() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(
        "DELETE FROM post_tag; UPDATE post SET deleted_at = now() WHERE id = 101; \
         INSERT INTO post_tag SELECT p, t, 1, 0, false, NULL FROM unnest(ARRAY[100, 101, 210]) p, unnest(ARRAY[1, 5, 7]) t; \
         INSERT INTO post_tag VALUES (100, 2, 2, 0, false, NULL)",
    )
    .await;
    let done = unit(lab.pool(), editor(), async {
        // The tag 5 is deleted, 7 is of another org, and the link to 2 is.
        assert_eq!(Repo::detach(Post::tags, 100, [5, 7, 2, 99]).await?, 0);
        for post in [101, 210, 999] {
            assert_eq!(Repo::detach(Post::tags, post, [1]).await?, 0);
        }
        assert_eq!(Repo::detach(Post::tags, 100, Vec::<i64>::new()).await?, 0);
        assert_eq!(Repo::detach(Post::tags, 100, [1, 5, 1]).await?, 1);
        Ok(())
    });
    done.await.expect("unlinked");
    let left: Vec<(i64, i64)> = lab
        .rows("SELECT post_id, tag_id FROM post_tag ORDER BY 1, 2")
        .await;
    let other = [101, 210].into_iter();
    let other = other.flat_map(|post| [1, 5, 7].map(|tag| (post, tag)));
    let all: Vec<_> = [(100, 2), (100, 5), (100, 7)]
        .into_iter()
        .chain(other)
        .collect();
    assert_eq!(left, all);
}

/// What a relation holds its links to is written in each one it makes, and tells its links from another's.
#[tokio::test]
async fn a_relation_that_holds_the_rest_of_the_key_is_written_through_and_any_other_is_read_alone()
{
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    let done = unit(lab.pool(), For::Job, async {
        let projects = Repo::<Project>::unscoped;
        projects().attach(Project::owners, 1, [1, 2]).await?;
        projects().attach(Project::guests, 1, [2, 3]).await?;
        projects().detach(Project::guests, 1, [2]).await?;
        projects().attach(Project::guests, 1, [3, 4]).await?;
        assert_eq!(projects().detach(Project::owners, 1, [1, 3]).await?, 1);
        let owners = Repo::<Person>::unscoped()
            .of(Project::owners, 1)
            .select(Person::id)
            .all()
            .await?;
        let guests = Repo::<Person>::unscoped()
            .of(Project::guests, 1)
            .select(Person::id)
            .order_by(Person::id.asc())
            .all()
            .await?;
        assert_eq!((owners, guests), (vec![2], vec![3, 4]));
        Ok(())
    });
    done.await.expect("written");
    macro_rules! refuses {
        ($($relation:expr),+ $(,)?) => {$(
            // Of no row as of one.
            for to in [vec![], vec![3]] {
                let met = unit(lab.pool(), For::Job, async { Repo::<Project>::unscoped().attach($relation, 1, to.clone()).await.map(drop) });
                assert_eq!(refused(met.await), ALONE);
                let met = unit(lab.pool(), For::Job, async { Repo::<Project>::unscoped().detach($relation, 1, to).await.map(drop) });
                assert_eq!(refused(met.await), ALONE);
            }
        )+};
    }
    refuses!(
        Project::late,
        // Of the row it reaches, though the link holds no such column.
        Project::guests.filter(Person::name.eq("p3")),
        Project::guests.filter(Person::id.eq(3)),
        Project::guests.limit(1),
        Project::guests.filter(Membership::since.eq(0)),
        Project::guests.filter(Membership::since.gt(0)),
        Project::guests.filter(Membership::role.eq(1)),
        Project::guests.filter(Option::<Condition<Membership>>::None),
        Project::anyone,
        Project::staff,
        Project::either,
    );
    let said = unit(lab.pool(), For::Job, async {
        let link = Link::to(3).set(Membership::role, 1);
        Repo::<Project>::unscoped()
            .attach(Project::guests, 1, [link])
            .await
    });
    assert_eq!(
        refused(said.await),
        "rows[0]: `Membership.role` is not written: the relation says this column of each of its links: leave it out of the `Link`"
    );
}

#[tokio::test]
async fn a_relation_read_alone_is_refused_to_who_may_erase_no_link_of_it() {
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    for to in [vec![], vec![3]] {
        let reader = For::Caller(ability(|rules| {
            rules.can(Read, (Project, Person));
        }));
        let met = unit(lab.pool(), reader, async {
            Repo::detach(Project::late, 1, to).await
        });
        assert_eq!(refused(met.await), ALONE);
    }
    // One who goes on past it commits nothing.
    let went_on = unit(lab.pool(), For::Job, async {
        let projects = Repo::<Project>::unscoped;
        let none = Vec::<i64>::new;
        assert!(projects().attach(Project::late, 1, none()).await.is_err());
        Ok(())
    });
    assert!(went_on.await.is_err());
    let went_on = unit(lab.pool(), For::Job, async {
        let projects = Repo::<Project>::unscoped;
        let none = Vec::<i64>::new;
        assert!(projects().detach(Project::late, 1, none()).await.is_err());
        Ok(())
    });
    assert!(went_on.await.is_err());
}

/// One course at most, of many students each.
#[entity]
struct Course {
    id: i64,
    #[relation(key = (course_id, student_id))]
    students: BelongsToMany<Person, Enrollment>,
}

#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
#[entity]
struct Enrollment {
    id: i64,
    course_id: i64,
    course: BelongsTo<Course>,
    #[column(unique)]
    student_id: i64,
    #[relation(key = student_id)]
    student: BelongsTo<Person>,
}

#[tokio::test]
async fn a_link_unique_by_one_column_alone_is_said_what_it_lacks() {
    let lab = Lab::new().await;
    let courses = Repo::<Course>::unscoped;
    let said = "a relation is written through where the two columns of its links are unique together, and here one of \
                them is unique alone: make `Enrollment.course_id` and `Enrollment.student_id` unique together";
    let met = unit(lab.pool(), For::Job, async {
        courses().attach(Course::students, 1, [1]).await
    });
    assert_eq!(refused(met.await), said);
    let met = unit(lab.pool(), For::Job, async {
        courses().detach(Course::students, 1, [1]).await
    });
    assert_eq!(refused(met.await), said);
    let met = unit(lab.pool(), For::Job, async {
        courses().sync(Course::students, 1, [1]).await
    });
    assert_eq!(refused(met.await), said);
    let met = unit(lab.pool(), For::Job, async {
        let some = Course::students.filter(Enrollment::id.gt(0));
        courses().attach(some, 1, [1]).await
    });
    assert_eq!(refused(met.await), ALONE);
}

/// Its key is made as any new row's is, and its pair finds it.
#[tokio::test]
async fn a_link_keyed_by_a_column_of_its_own_is_found_by_its_pair() {
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    let done = unit(lab.pool(), For::Job, async {
        let projects = Repo::<Project>::unscoped;
        let made = projects().attach(Project::seats, 1, [1, 2]).await?;
        let again = projects().attach(Project::seats, 1, [2, 3]).await?;
        let (Insertion::New(second), Insertion::Existing(stood)) = (&made[1], &again[0]) else {
            panic!("{made:?} {again:?}");
        };
        assert_eq!((second.id, second.rank), (stood.id, 1));
        let read = projects()
            .with(Project::seats.order_by(Person::id.asc()).with(Seat))
            .filter(Project::id.eq(1))
            .one()
            .await?;
        let (_, seats) = read.expect("a project");
        assert_eq!(
            seats
                .iter()
                .map(|(person, seat)| (person.id, seat.person_id))
                .collect::<Vec<_>>(),
            [(1, 1), (2, 2), (3, 3)]
        );
        assert_eq!(projects().detach(Project::seats, 1, [1, 3, 4]).await?, 2);
        Ok(())
    });
    done.await.expect("written");
}

#[tokio::test]
async fn a_row_is_linked_to_others_of_its_own_entity() {
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    let done = unit(lab.pool(), For::Job, async {
        let people = Repo::<Person>::unscoped;
        people().attach(Person::follows, 1, [2, 3, 1]).await?;
        people().attach(Person::followers, 1, [4]).await?;
        let of = |relation| {
            people()
                .of(relation, 1)
                .select(Person::id)
                .order_by(Person::id.asc())
                .all()
        };
        assert_eq!(of(Person::follows).await?, [1, 2, 3]);
        let followers = people()
            .of(Person::followers, 1)
            .select(Person::id)
            .order_by(Person::id.asc())
            .all()
            .await?;
        assert_eq!(followers, [1, 4]);
        let read = people()
            .with(Person::follows.order_by(Person::id.asc()))
            .with(Person::followers.count())
            .order_by(Person::id.asc())
            .all()
            .await?;
        let read: Vec<_> = read
            .iter()
            .map(|(one, follows, many)| {
                (
                    one.id,
                    follows.iter().map(|one| one.id).collect::<Vec<_>>(),
                    *many,
                )
            })
            .collect();
        assert_eq!(
            read[..4],
            [
                (1, vec![1, 2, 3], 2),
                (2, vec![], 1),
                (3, vec![], 1),
                (4, vec![1], 0)
            ]
        );
        let popular = people()
            .filter(Person::followers.has(Person::name.eq("p4")))
            .select(Person::id)
            .all()
            .await?;
        assert_eq!(popular, [1]);
        assert_eq!(people().detach(Person::followers, 1, [1, 2, 4]).await?, 2);
        Ok(())
    });
    done.await.expect("written");
    let left: Vec<(i64, i64)> = lab
        .rows("SELECT follower_id, followed_id FROM follow ORDER BY 1, 2")
        .await;
    assert_eq!(left, [(1, 2), (1, 3)]);
}
