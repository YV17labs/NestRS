//! Covers `nest-rs-database`'s `src/relation_criteria.rs`: what a relation reaches through a link is what a
//! select of the links, each with the row it points to, answers.

use nest_rs_authz::Read;
use nest_rs_database::__private::Entity;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect};

use crate::BLOG;
use crate::blog::{Author, For, Post, PostTag, TAGS, Tag, ability, unit};
use crate::lab::Lab;

/// By the tenant, by rules asking relations, some of the links and of the tags, and everyone.
fn callers() -> [For; 4] {
    let tenant = ability(|rules| {
        rules.tenant(1).can(Read, (Author, Post, Tag, PostTag));
    });
    let related = ability(|rules| {
        rules.can(Read, Author);
        rules
            .can(Read, Post)
            .when(Post::author.has(Author::banned.eq(false)));
        rules
            .can(Read, Tag)
            .when(Tag::author.has(Author::org_id.eq(1)));
        rules
            .can(Read, PostTag)
            .when(PostTag::post.has(Post::org_id.eq(1)));
    });
    let some = ability(|rules| {
        rules.can(Read, (Author, Post));
        rules.can(Read, Tag).when(Tag::id.ne(3));
        rules.can(Read, PostTag).when(PostTag::position.gt(2));
        rules
            .cannot(Read, Tag)
            .when(Tag::posts.has(Post::id.eq(110)) & Tag::id.gt(20));
    });
    [
        For::Caller(tenant),
        For::Caller(related),
        For::Caller(some),
        For::Job,
    ]
}

fn every<E: Entity>(everyone: bool) -> RepoSelect<E> {
    match everyone {
        true => Repo::unscoped().limit(None),
        false => Repo::scoped(Read),
    }
}

/// Each link of `post` a caller sees whose tag they see, with it, by the place of the link.
async fn model(everyone: bool, post: i64) -> Result<Vec<(Tag, PostTag)>, RepoError> {
    let links = every::<PostTag>(everyone).filter(PostTag::post_id.eq(post));
    let mut links = links.with(PostTag::tag).all().await?;
    links.sort_by_key(|(link, _)| (link.position, link.tag_id));
    Ok(links
        .into_iter()
        .filter_map(|(link, tag)| Some((tag?, link)))
        .collect())
}

/// What tells a post by its links.
type Keep<'a> = &'a dyn Fn(&[(Tag, PostTag)]) -> bool;

fn ids(tags: &[Tag]) -> Vec<i64> {
    tags.iter().map(|tag| tag.id).collect()
}

fn shown<T: std::fmt::Debug>(value: T) -> String {
    format!("{value:?}")
}

#[tokio::test]
async fn what_is_linked_is_what_a_select_of_the_links_answers() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    let mut met = 0;
    for (place, caller) in callers().into_iter().enumerate() {
        let everyone = place == 3;
        let read = unit(lab.pool(), caller, async move {
            let mut met = 0;
            let posts = || every::<Post>(everyone).order_by(Post::id.asc());
            let plain = posts().all().await?;
            let mut linked = Vec::new();
            for post in &plain {
                linked.push(model(everyone, post.id).await?);
            }
            let tags =
                |of: &[(Tag, PostTag)]| of.iter().map(|(tag, _)| shown(tag)).collect::<Vec<_>>();
            // The rows, with their link and without, and those of rows at hand.
            let read = posts().with(Post::tags).all().await?;
            let whole = posts().with(Post::tags.with(PostTag)).all().await?;
            let loaded = every_load(everyone, plain.clone()).await?;
            assert!(read.len() == plain.len() && whole.len() == plain.len());
            for (place, links) in linked.iter().enumerate() {
                assert_eq!(
                    read[place].1.iter().map(shown).collect::<Vec<_>>(),
                    tags(links)
                );
                assert_eq!(shown(&whole[place].1), shown(links));
                assert_eq!(shown(&loaded[place].1), shown(&read[place].1));
                met += links.len();
            }
            // Beside a tag, what a relation of its own adds, and the link last, or first.
            let beside = posts()
                .with(Post::tags.with(Tag::author).with(PostTag).with(Tag::posts))
                .all()
                .await?;
            let first = posts()
                .with(Post::tags.with(PostTag).with(Tag::author))
                .all()
                .await?;
            for ((_, one), (_, other)) in beside.iter().zip(&first) {
                for ((tag, author, link, posts), (same, by, sames)) in one.iter().zip(other) {
                    assert_eq!(
                        (shown(tag), shown(author), shown(link)),
                        (shown(same), shown(sames), shown(by))
                    );
                    assert_eq!(
                        (link.tag_id, tag.author_id.is_none()),
                        (tag.id, tag.author_id.is_none())
                    );
                    let of = every::<Post>(everyone)
                        .of(Tag::posts, tag.id)
                        .order_by(Post::id.asc());
                    let mut posts: Vec<i64> = posts.iter().map(|post| post.id).collect();
                    posts.sort_unstable();
                    assert_eq!(posts, of.select(Post::id).all().await?);
                }
            }
            // How many, whether there is one, and by what each holds.
            let counted = posts()
                .with(Post::tags.count())
                .with(Post::tags.exists())
                .all()
                .await?;
            let last = posts()
                .with(Post::tags.aggregate(PostTag::position.max()))
                .all()
                .await?;
            let named = posts()
                .with(Post::tags.aggregate(PostTag::tag.select(Tag::name).max()))
                .all()
                .await?;
            for (place, links) in linked.iter().enumerate() {
                assert_eq!(
                    (counted[place].1, counted[place].2),
                    (links.len() as i64, !links.is_empty())
                );
                assert_eq!(
                    last[place].1,
                    links.iter().map(|(_, link)| link.position).max()
                );
                assert_eq!(
                    named[place].1,
                    links.iter().map(|(tag, _)| tag.name.clone()).max()
                );
            }
            let kept = |keep: Keep<'_>| -> Vec<i64> {
                let kept = plain.iter().zip(&linked).filter(|(_, links)| keep(links));
                kept.map(|(post, _)| post.id).collect()
            };
            for name in ["a", "d", "h", "l", "q", "w"] {
                let by_tag = posts()
                    .filter(Post::tags.has(Tag::name.eq(name)))
                    .select(Post::id)
                    .all()
                    .await?;
                assert_eq!(
                    by_tag,
                    kept(&|links| links.iter().any(|(tag, _)| tag.name == name))
                );
                let without = posts()
                    .filter(!Post::tags.has(Tag::name.eq(name)))
                    .select(Post::id)
                    .all()
                    .await?;
                assert_eq!(
                    without,
                    kept(&|links| !links.iter().any(|(tag, _)| tag.name == name))
                );
            }
            for at in [0, 3, 9, 16] {
                let by_link = posts()
                    .filter(Post::tags.has(PostTag::position.eq(at)))
                    .select(Post::id)
                    .all()
                    .await?;
                assert_eq!(
                    by_link,
                    kept(&|links| links.iter().any(|(_, link)| link.position == at))
                );
                let first = Post::tags.limit(2).has(Tag::id.gt(at));
                let first = posts().filter(first).select(Post::id).all().await?;
                assert_eq!(
                    first,
                    kept(&|links| links.iter().take(2).any(|(tag, _)| tag.id > at))
                );
                let first = Post::tags.limit(2).has(PostTag::position.gt(at));
                let first = posts().filter(first).select(Post::id).all().await?;
                assert_eq!(
                    first,
                    kept(&|links| links.iter().take(2).any(|(_, link)| link.position > at))
                );
            }
            // Of either, each narrowed and put in order at its use.
            let named = posts()
                .with(
                    Post::tags
                        .filter(Tag::name.lt("m"))
                        .order_by(Tag::name.desc()),
                )
                .all()
                .await?;
            let placed = posts()
                .with(
                    Post::tags
                        .filter(PostTag::pinned.eq(true))
                        .limit(2)
                        .with(PostTag),
                )
                .all()
                .await?;
            let pinned = posts().with(Post::pinned_tags.with(PostTag)).all().await?;
            let two = posts()
                .with(Post::tags.order_by(Tag::name.asc()).offset(1).limit(2))
                .all()
                .await?;
            for (place, links) in linked.iter().enumerate() {
                let mut by_name: Vec<_> = links.iter().collect();
                by_name.sort_by(|(one, _), (other, _)| one.name.cmp(&other.name));
                let below = by_name
                    .iter()
                    .rev()
                    .filter(|(tag, _)| &*tag.name < "m")
                    .map(|(tag, _)| tag.id);
                assert_eq!(ids(&named[place].1), below.collect::<Vec<_>>());
                let of_pinned = links
                    .iter()
                    .filter(|(_, link)| link.pinned)
                    .take(2)
                    .collect::<Vec<_>>();
                assert_eq!(shown(&placed[place].1), shown(of_pinned));
                let of_pinned = by_name
                    .iter()
                    .filter(|(_, link)| link.pinned)
                    .collect::<Vec<_>>();
                assert_eq!(shown(&pinned[place].1), shown(of_pinned));
                let next = by_name.iter().skip(1).take(2).map(|(tag, _)| tag.id);
                assert_eq!(ids(&two[place].1), next.collect::<Vec<_>>());
            }
            // The rows of one alone, in the order its declaration says, by pages, narrowed by either.
            for (post, links) in plain.iter().zip(&linked) {
                let of = || every::<Tag>(everyone).of(Post::tags, post.id);
                assert_eq!(
                    of().all().await?.iter().map(shown).collect::<Vec<_>>(),
                    tags(links)
                );
                assert_eq!(of().count().await?, links.len() as u64);
                let page = of().offset(1).limit(2).all().await?;
                assert_eq!(
                    ids(&page),
                    links
                        .iter()
                        .skip(1)
                        .take(2)
                        .map(|(tag, _)| tag.id)
                        .collect::<Vec<_>>()
                );
                let by_name = of()
                    .order_by(Tag::name.asc())
                    .filter(Tag::name.lt("m"))
                    .all()
                    .await?;
                let mut model: Vec<_> = links.iter().filter(|(tag, _)| &*tag.name < "m").collect();
                model.sort_by(|(one, _), (other, _)| one.name.cmp(&other.name));
                assert_eq!(
                    ids(&by_name),
                    model.iter().map(|(tag, _)| tag.id).collect::<Vec<_>>()
                );
                let pinned = every::<Tag>(everyone)
                    .of(Post::pinned_tags, post.id)
                    .all()
                    .await?;
                let mut model: Vec<_> = links.iter().filter(|(_, link)| link.pinned).collect();
                model.sort_by(|(one, _), (other, _)| one.name.cmp(&other.name));
                assert_eq!(
                    ids(&pinned),
                    model.iter().map(|(tag, _)| tag.id).collect::<Vec<_>>()
                );
                let bounded = every::<Tag>(everyone)
                    .of(Post::tags.limit(3), post.id)
                    .all()
                    .await?;
                assert_eq!(
                    ids(&bounded),
                    links
                        .iter()
                        .take(3)
                        .map(|(tag, _)| tag.id)
                        .collect::<Vec<_>>()
                );
            }
            Ok(met)
        });
        met += read.await.expect("rows");
    }
    assert!(met > 100, "{met}");
}

async fn every_load(everyone: bool, posts: Vec<Post>) -> Result<Vec<(Post, Vec<Tag>)>, RepoError> {
    match everyone {
        true => Repo::<Post>::unscoped().load(posts, Post::tags).await,
        false => Repo::<Post>::load(posts, Post::tags).await,
    }
}
