//! Covers `src/seed/parents.rs`: the rows that those a factory makes point to, and their one tenant.

use nest_rs_database::__private::BelongsTo;
use nest_rs_orm::__private::{Fake, Insertion, Repo, RepoError, factory};
use nest_rs_orm_macros::entity;
use uuid::Uuid;

use crate::countries::{COUNTRIES, Country, Customer, NewCountry, NewCustomer};
use crate::lab::Lab;
use crate::press::{
    Attachment, AttachmentFactory, Comment, CommentFactory, LabelFactory, NewAttachment, NewUser,
    Org, OrgFactory, Post, PostFactory, User, UserFactory, press,
};
use crate::projects::{
    Membership, NewMembership, NewPerson, NewProject, PROJECTS, Person, Project,
};

/// A row of each table points to rows of its own org alone.
const ONE_TENANT: &str = "NOT EXISTS (
    SELECT FROM press.post p JOIN press.user u ON u.id = p.author_id WHERE u.org_id <> p.org_id)
 AND NOT EXISTS (
    SELECT FROM press.comment c JOIN press.post p ON p.id = c.post_id JOIN press.user u ON u.id = c.by_id
    WHERE p.org_id <> c.org_id OR u.org_id <> c.org_id)
 AND NOT EXISTS (
    SELECT FROM press.attachment a JOIN press.post p ON p.id = a.post_id JOIN press.user u ON u.id = a.sent_by
    WHERE p.org_id <> u.org_id)";

impl Lab {
    /// How many orgs, users, posts and comments there are.
    async fn press_holds(&mut self) -> [i64; 4] {
        assert!(self.is(ONE_TENANT).await, "a row points to another org's");
        let held = self.rows::<(i64, i64, i64, i64)>(
            "SELECT (SELECT count(*) FROM press.org), (SELECT count(*) FROM press.user), \
             (SELECT count(*) FROM press.post), (SELECT count(*) FROM press.comment)",
        );
        let (orgs, users, posts, comments) = held.await[0];
        [orgs, users, posts, comments]
    }

    /// In SQL: `soft_delete` goes on to each entity linked that points to a post, and one of another
    /// test has no table here.
    pub(crate) async fn delete_post(&mut self, id: Uuid) {
        self.execute(&format!(
            "UPDATE press.post SET deleted_at = now() WHERE id = '{id}'"
        ))
        .await;
    }
}

/// What `refused` is refused for.
async fn why<T>(refused: impl Future<Output = Result<T, RepoError>>) -> String {
    match refused.await {
        Ok(_) => panic!("it is made"),
        Err(met @ RepoError::Other { .. }) => met.to_string(),
        Err(met) => panic!("{met:?}"),
    }
}

/// Two orgs, and a user of each.
async fn two_orgs() -> Result<(User, User), RepoError> {
    let ada = UserFactory::new().named("Ada").insert().await?;
    let bo = UserFactory::new().named("Bo").insert().await?;
    assert_ne!(ada.org_id, bo.org_id);
    Ok((ada, bo))
}

#[tokio::test]
async fn a_row_comes_with_its_parents_in_one_tenant() {
    let mut lab = Lab::holding(press()).await;
    let comments = lab.made(CommentFactory::new().insert_many(100)).await;
    let comments = comments.expect("a hundred comments");
    assert_eq!(lab.press_holds().await, [1, 200, 100, 100]);
    assert!(
        comments
            .iter()
            .all(|comment| comment.org_id == comments[0].org_id)
    );

    // Those a definition reads are those its row points to.
    assert!(
        lab.is(
            "NOT EXISTS (SELECT FROM press.comment c JOIN press.user u ON u.id = c.by_id \
                WHERE NOT starts_with(c.body, u.name))"
        )
        .await
    );
}

#[tokio::test]
async fn a_parent_is_given_or_found_by_its_key_or_made_as_told() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let (ada, _) = two_orgs().await?;
        let given = PostFactory::new().set(Post::author, &ada);
        let found = PostFactory::new().set(Post::author_id, ada.id);
        let mut hers = given.published().insert_many(3).await?;
        hers.extend(found.insert_many(2).await?);
        assert!(hers.iter().all(|post| post.author_id == ada.id));
        assert!(hers.iter().all(|post| post.org_id == ada.org_id));

        // What a key says of one parent is said of the ones made before it.
        let comment = CommentFactory::new().set(Comment::by_id, ada.id);
        let comment = comment.insert().await?;
        assert_eq!((comment.by_id, comment.org_id), (ada.id, ada.org_id));

        let cy = UserFactory::new().named("Cy");
        let his = PostFactory::new().set(Post::author, cy).insert_many(3);
        let his = his.await?;
        assert!(his.iter().all(|post| post.author_id == his[0].author_id));
        let cy = Repo::<User>::unscoped().find_by_id(his[0].author_id);
        assert_eq!(cy.await?.expect("the author").name, "Cy");

        Ok(his[0].id)
    });
    let deleted = made.await.expect("they are made");
    // Ada, Bo, the author of the post she comments, and Cy.
    assert_eq!(lab.press_holds().await, [3, 4, 9, 1]);
    lab.delete_post(deleted).await;

    let refused = lab.made(async {
        let missing = PostFactory::new().set(Post::author_id, Uuid::nil());
        let missing = missing.insert().await.expect_err("no such author");
        let deleted = CommentFactory::new().set(Comment::post_id, deleted);
        let deleted = deleted.insert().await.expect_err("it is deleted");
        let nowhere = UserFactory::new().set(User::org_id, Uuid::nil());
        let nowhere = nowhere.insert().await.expect_err("no such org");
        Ok([missing, deleted, nowhere].map(|met| met.to_string()))
    });
    assert_eq!(
        refused.await.expect("each is refused"),
        [
            "`author_id` points to no live row of `press.user`",
            "`post_id` points to no live row of `press.post`",
            "`org_id` points to no live row of `press.org`",
        ]
    );
}

#[tokio::test]
async fn among_reaches_the_parents_of_the_parents_in_turn() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let org = OrgFactory::new().insert().await?;
        let staff = UserFactory::new().set(User::org_id, org.id);
        let staff = staff.insert_many(3).await?;
        let turns = |turns: [usize; 5]| turns.map(|turn| staff[turn].id);

        let comments = CommentFactory::new().among(&staff).insert_many(5).await?;
        // The author of a post is not who comments on it.
        assert_eq!(
            comments.each_by(|comment| comment.by_id),
            turns([1, 2, 0, 2, 0])
        );
        let mut posts = Vec::new();
        for comment in &comments {
            let post = Repo::<Post>::unscoped().find_by_id(comment.post_id);
            posts.push(post.await?.expect("its post"));
        }
        assert_eq!(posts.each_by(|post| post.author_id), turns([0, 1, 2, 0, 1]));

        let more = CommentFactory::new().among(&posts[..2]).among(&staff);
        let more = more.insert_many(3).await?;
        let on = [0, 1, 0].map(|turn: usize| posts[turn].id);
        assert_eq!(more.each_by(|comment| comment.post_id), on);

        // What a parent's own factory chooses among is no other's.
        let post = PostFactory::new().among(&staff[..1]);
        let alone = CommentFactory::new().set(Comment::post, post).insert();
        let alone = alone.await?;
        assert_eq!(alone.org_id, org.id);
        assert!(staff.iter().all(|user| user.id != alone.by_id));
        Ok(())
    });
    made.await.expect("they are made");
    assert_eq!(lab.press_holds().await, [1, 4, 6, 9]);
}

trait EachBy<T> {
    fn each_by(&self, id: fn(&T) -> Uuid) -> Vec<Uuid>;
}

impl<T> EachBy<T> for Vec<T> {
    fn each_by(&self, id: fn(&T) -> Uuid) -> Vec<Uuid> {
        self.iter().map(id).collect()
    }
}

#[tokio::test]
async fn one_tenant_is_said_by_whatever_is_given() {
    let lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let (ada, bo) = two_orgs().await?;
        let post = PostFactory::new().set(Post::author, &ada).insert().await?;
        let comment = CommentFactory::new;
        let hers = || PostFactory::new().set(Post::org_id, ada.org_id);
        for said in [
            comment().set(Comment::org_id, ada.org_id),
            comment().set(Comment::by, &ada),
            comment().set(
                Comment::by,
                UserFactory::new().set(User::org_id, ada.org_id),
            ),
            comment().set(Comment::post, PostFactory::new().set(Post::author, &ada)),
            comment().among(std::slice::from_ref(&ada)),
            comment().set(Comment::post_id, post.id),
            comment().set(Comment::by_id, ada.id),
            comment().set(
                Comment::replied,
                &comment().set(Comment::post, &post).insert().await?,
            ),
            comment()
                .set(Comment::by, UserFactory::new().named("Di"))
                .set(Comment::post, hers()),
        ] {
            for comment in said.insert_many(2).await? {
                assert_eq!(comment.org_id, ada.org_id);
            }
        }
        // Nothing says it: it is the first parent's.
        let elsewhere = comment().insert_many(2).await?;
        assert_eq!(elsewhere[0].org_id, elsewhere[1].org_id);
        assert_ne!(elsewhere[0].org_id, ada.org_id);

        let before = Repo::<User>::unscoped().count().await?;
        let post_of = |key: &str| {
            format!("`PostFactory` makes rows of one tenant, and `{key}` points to one of another")
        };
        let comment_of = |key: &str| post_of(key).replace("PostFactory", "CommentFactory");
        let among =
            "`PostFactory` makes rows of one tenant, and a `User` of `.among` is of another";
        let bos = || std::slice::from_ref(&bo);
        assert_eq!(
            why(hers().set(Post::author, &bo).insert()).await,
            post_of("author_id")
        );
        assert_eq!(
            why(hers().set(Post::author_id, bo.id).insert()).await,
            post_of("author_id")
        );
        assert_eq!(why(hers().among(bos()).insert()).await, among);
        assert_eq!(
            why(PostFactory::new()
                .among(&[ada.clone(), bo.clone()])
                .insert())
            .await,
            among
        );
        let theirs = comment().set(Comment::by, &bo);
        assert_eq!(
            why(theirs.set(Comment::post, hers()).insert()).await,
            comment_of("post_id")
        );
        let theirs = comment().set(Comment::post, hers()).set(Comment::by, &bo);
        assert_eq!(why(theirs.insert()).await, comment_of("by_id"));
        let theirs = comment().set(Comment::post, PostFactory::new().among(bos()));
        assert_eq!(
            why(theirs.set(Comment::org_id, ada.org_id).insert()).await,
            among
        );
        assert_eq!(
            Repo::<User>::unscoped().count().await?,
            before,
            "a row was made"
        );

        let moved = hers()
            .each(move |post, n| post.set_if_some(Post::org_id, (n == 1).then_some(bo.org_id)));
        assert_eq!(
            why(moved.insert_many(2)).await,
            "`PostFactory` makes rows of one tenant, and a row says another `org_id`"
        );
        Ok(())
    });
    made.await.expect("each says so");
}

/// It says no org, nor whose a user is.
#[factory(User)]
struct LoneUserFactory;

impl LoneUserFactory {
    fn definition(fake: &mut Fake) -> NewUser {
        NewUser {
            name: fake.name(),
            email: fake.email(),
        }
    }
}

#[entity]
struct Category {
    id: Uuid,
    #[column(granted)]
    parent_id: Option<Uuid>,
    parent: BelongsTo<Category>,
}

#[factory(Category, parent = CategoryFactory)]
struct CategoryFactory;

impl CategoryFactory {
    fn definition(_: &mut Fake) -> NewCategory {
        NewCategory {}
    }
}

#[tokio::test]
async fn what_a_factory_cannot_make_is_refused_by_what_to_write() {
    let mut lab = Lab::holding(press()).await;
    lab.execute("CREATE TABLE category (id uuid PRIMARY KEY, parent_id uuid REFERENCES category)")
        .await;
    let made = lab.made(async {
        let org = OrgFactory::new().insert().await?;
        let lone = LoneUserFactory::new().set(User::org_id, org.id).insert();
        let post = PostFactory::new().set(Post::author, &lone.await?).insert();
        let post = post.await?;
        let moved =
            CommentFactory::new().each(move |comment, _| comment.set(Comment::post_id, post.id));
        let nobody: [User; 0] = [];
        Ok([
            why(LoneUserFactory::new().insert()).await,
            why(moved.insert()).await,
            why(PostFactory::new().among(&nobody).insert()).await,
            why(CategoryFactory::new().insert()).await,
        ])
    });
    assert_eq!(
        made.await.expect("each is refused"),
        [
            "`LoneUserFactory` cannot say the `org_id` of its rows: write `.set(User::org_id, …)`, \
             or give it a parent that has one",
            "`CommentFactory`: a row says another `post_id` than the parent it is made with: give \
             the parent, `.set(Comment::post, …)` or `.among(…)`",
            "`PostFactory` is to choose a `User` among none",
            "`CategoryFactory` makes its parents without end: leave out of #[factory] the one that \
             comes back to it",
        ]
    );
    assert!(lab.is("NOT EXISTS (SELECT FROM category)").await);
}

#[tokio::test]
async fn a_key_said_of_a_relation_left_out_is_of_the_one_tenant() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let (ada, bo) = two_orgs().await?;
        let comment = CommentFactory::new;
        let hers = comment().set(Comment::by, &ada).insert().await?;
        let his = comment().set(Comment::by, &bo).insert().await?;

        // It says whose the rows are, as a relation named does.
        let replies = comment().set(Comment::reply_to, Some(his.id));
        let replies = replies.insert_many(2).await?;
        assert!(replies.iter().all(|reply| reply.org_id == bo.org_id));
        let mixed = comment().each(move |reply, n| {
            reply.set_if_some(Comment::reply_to, (n == 1).then_some(Some(hers.id)))
        });
        let mixed = mixed.set(Comment::org_id, ada.org_id).insert_many(2);
        assert_eq!(mixed.await?[1].reply_to, Some(hers.id));

        let elsewhere = "`CommentFactory` makes rows of one tenant, and `reply_to` points to one of \
                         another";
        let on_his = || comment().set(Comment::reply_to, Some(his.id));
        assert_eq!(
            why(on_his().set(Comment::by, &ada).insert()).await,
            elsewhere
        );
        let each = comment().set(Comment::by, &ada);
        let each = each.each(move |reply, n| {
            let on = if n == 0 { hers.id } else { his.id };
            reply.set(Comment::reply_to, Some(on))
        });
        assert_eq!(why(each.insert_many(2)).await, elsewhere);

        // Nor is one of a table that says no tenant.
        let post = Repo::<Post>::unscoped().find_by_id(hers.post_id).await?;
        let sent = UnsentFactory::new().set(Attachment::post, &post.expect("her post"));
        assert_eq!(
            why(sent.set(Attachment::sent_by, bo.id).insert()).await,
            "`UnsentFactory` makes rows of one tenant, and `sent_by` points to one of another"
        );
        Ok(())
    });
    made.await.expect("each says so");
    lab.press_holds().await;
}

/// Who sends it is left out.
#[factory(Attachment, post = PostFactory)]
struct UnsentFactory;

impl UnsentFactory {
    fn definition(fake: &mut Fake) -> NewAttachment {
        NewAttachment { path: fake.slug() }
    }
}

#[tokio::test]
async fn rows_that_nothing_chooses_among_are_refused() {
    let lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let ada = UserFactory::new().insert().await?;
        let label = LabelFactory::new().insert_many(1).await?;
        let staff = std::slice::from_ref(&ada);
        let unused = |factory: &str, entity: &str| {
            format!(
                "`{factory}` is to choose a `{entity}` among some, and no parent left to it is one"
            )
        };
        assert_eq!(
            why(PostFactory::new().among(&label).insert()).await,
            unused("PostFactory", "Label")
        );
        let given = PostFactory::new().set(Post::author, &ada).among(staff);
        assert_eq!(why(given.insert()).await, unused("PostFactory", "User"));
        let nearer = PostFactory::new().among(staff);
        let nearer = CommentFactory::new()
            .set(Comment::post, nearer)
            .set(Comment::by, &ada);
        assert_eq!(
            why(nearer.among(staff).insert()).await,
            unused("CommentFactory", "User")
        );
        // None to make chooses none.
        let nobody: [User; 0] = [];
        let none = PostFactory::new().among(&nobody).insert_many(0).await?;
        assert!(none.is_empty());
        let none = PostFactory::new().among(&label).insert_many(0).await?;
        assert!(none.is_empty());
        Ok(())
    });
    made.await.expect("each says so");
}

#[tokio::test]
async fn a_call_of_no_row_counts_as_any_other() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let given = || CommentFactory::new().set(Comment::post, PostFactory::new());
        assert!(CommentFactory::new().insert_many(0).await?.is_empty());
        assert!(given().insert_many(0).await?.is_empty());
        assert_eq!(Repo::<Org>::unscoped().count().await?, 0);
        // The author of its post and who says it, twice.
        let user = UserFactory::new().insert().await?;
        assert!(user.email.ends_with(".4000000@example.com"), "{user:?}");
        Ok(())
    });
    made.await.expect("they are made");
    assert_eq!(lab.press_holds().await, [1, 1, 0, 0]);
}

#[tokio::test]
async fn rows_of_no_tenant_have_their_parents_of_one() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(AttachmentFactory::new().insert_many(3)).await;
    assert_eq!(made.expect("three attachments").len(), 3);
    assert_eq!(lab.press_holds().await, [1, 6, 3, 0]);
}

#[factory(Country)]
struct CountryFactory;

impl CountryFactory {
    fn definition(fake: &mut Fake) -> NewCountry {
        NewCountry {
            code: fake.slug(),
            name: fake.country(),
        }
    }
}

#[factory(Customer, country = CountryFactory)]
struct CustomerFactory;

impl CustomerFactory {
    fn definition(_: &mut Fake) -> NewCustomer {
        NewCustomer { country_code: None }
    }
}

/// A customer of no country, unless it is told otherwise.
#[factory(Customer)]
struct StatelessFactory;

impl StatelessFactory {
    fn definition(_: &mut Fake) -> NewCustomer {
        NewCustomer { country_code: None }
    }

    fn settled(self) -> Self {
        self.set(Customer::country, CountryFactory::new())
    }
}

#[tokio::test]
async fn a_relation_goes_by_a_unique_column_and_an_optional_one_is_a_state() {
    let mut lab = Lab::new().await;
    lab.execute(COUNTRIES).await;
    lab.execute(
        "ALTER TABLE country ALTER id RESTART 100; ALTER TABLE customer ALTER id RESTART 100",
    )
    .await;
    let made = lab.made(async {
        let country = CountryFactory::new()
            .set(Country::code, "es")
            .insert()
            .await?;
        let new = CustomerFactory::new;
        let made = new().insert_many(2).await?;
        assert!(made.iter().all(|customer| customer.country_code.is_some()));
        assert_ne!(made[0].country_code, made[1].country_code);
        let spanish = new().set(Customer::country, &country).insert().await?;
        assert_eq!(spanish.country_code.as_deref(), Some("es"));
        let french = new().set(Customer::country_code, Some("fr".to_owned()));
        assert_eq!(french.insert().await?.country_code.as_deref(), Some("fr"));

        let stateless = StatelessFactory::new().insert().await?;
        assert_eq!(stateless.country_code, None);
        let settled = StatelessFactory::new().settled().insert_many(2).await?;
        assert!(settled[0].country_code.is_some());
        assert_eq!(settled[0].country_code, settled[1].country_code);
        Ok(())
    });
    made.await.expect("they are made");
    // France and Italy, Spain, one for each of two customers, and one for two.
    assert!(lab.is("(SELECT count(*) FROM country) = 6").await);
}

#[tokio::test]
async fn a_parent_the_attribute_names_is_not_left_out_by_hand() {
    let mut lab = Lab::new().await;
    lab.execute(COUNTRIES).await;
    let made = lab.made(async {
        let none = CustomerFactory::new().set(Customer::country_code, None);
        Ok(why(none.insert_many(2)).await)
    });
    assert_eq!(
        made.await.expect("it is refused"),
        "`CustomerFactory` is told of no `country`: leave it out of #[factory], where a row may \
         have none"
    );
}

#[tokio::test]
async fn a_call_refused_keeps_no_parent() {
    let mut lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let orphan = PostFactory::new()
            .each(|post, n| post.set_if_some(Post::author_id, (n == 1).then_some(Uuid::nil())));
        why(orphan.insert_many(2)).await;
        Ok(())
    });
    made.await.expect("its caller goes on");
    assert_eq!(lab.press_holds().await, [0, 0, 0, 0]);
}

#[tokio::test]
async fn lists_to_choose_among_meet_in_every_pair() {
    let lab = Lab::holding(press()).await;
    let made = lab.made(async {
        let org = OrgFactory::new().insert().await?;
        let staff = UserFactory::new()
            .set(User::org, &org)
            .insert_many(4)
            .await?;
        let posts = PostFactory::new().among(&staff).insert_many(6).await?;
        for (on, by) in [(4, 4), (2, 3), (3, 2), (2, 4), (4, 2), (6, 4), (1, 3)] {
            let comments = CommentFactory::new()
                .among(&posts[..on])
                .among(&staff[..by]);
            // Twice each.
            let comments = comments.insert_many(on * by * 2).await?;
            assert_eq!(
                comments[..on].to_vec().each_by(|comment| comment.post_id),
                posts[..on].to_vec().each_by(|post| post.id)
            );
            let mut pairs = std::collections::BTreeMap::<_, usize>::new();
            for comment in comments {
                *pairs.entry((comment.post_id, comment.by_id)).or_default() += 1;
            }
            assert_eq!(pairs.len(), on * by, "{on} posts, {by} users");
            assert!(pairs.values().all(|times| *times == 2), "{pairs:?}");
        }
        Ok(())
    });
    made.await.expect("they are made");
}

/// One user's, on a post of an org.
#[entity]
struct Draft {
    id: Uuid,
    #[column(tenant)]
    user_id: Uuid,
    user: BelongsTo<User>,
    post_id: Uuid,
    post: BelongsTo<Post>,
}

#[factory(Draft, user = UserFactory, post = PostFactory)]
struct DraftFactory;

impl DraftFactory {
    fn definition(_: &mut Fake, _: &User, post: &Post) -> NewDraft {
        NewDraft { post_id: post.id }
    }
}

/// Of an org it does not point to, under other names in its table.
#[entity]
struct Memo {
    id: Uuid,
    #[column(tenant, name = "organisation")]
    org_id: Uuid,
    #[column(name = "on_post")]
    post_id: Uuid,
    post: BelongsTo<Post>,
}

#[factory(Memo, post = PostFactory)]
struct MemoFactory;

impl MemoFactory {
    fn definition(_: &mut Fake, post: &Post) -> NewMemo {
        NewMemo { post_id: post.id }
    }
}

#[factory(Memo)]
struct LoneMemoFactory;

impl LoneMemoFactory {
    fn definition(_: &mut Fake) -> NewMemo {
        NewMemo {
            post_id: Uuid::nil(),
        }
    }
}

#[tokio::test]
async fn a_tenant_is_compared_with_those_of_its_kind() {
    let mut lab = Lab::holding(press()).await;
    lab.execute(
        "CREATE TABLE draft (
            id uuid PRIMARY KEY, user_id uuid NOT NULL REFERENCES press.user,
            post_id uuid NOT NULL REFERENCES press.post);
         CREATE TABLE memo (
            id uuid PRIMARY KEY, organisation uuid NOT NULL,
            on_post uuid NOT NULL REFERENCES press.post)",
    )
    .await;
    let made = lab.made(async {
        let (ada, bo) = two_orgs().await?;
        let post = PostFactory::new().set(Post::author, &ada).insert().await?;
        let draft = DraftFactory::new;
        draft().insert_many(2).await?;
        let hers = draft().set(Draft::user, &ada).insert().await?;
        assert_eq!(hers.user_id, ada.id);
        let on_it = draft().set(Draft::user_id, ada.id);
        on_it.set(Draft::post_id, post.id).insert().await?;
        let his = draft().set(Draft::user, &bo).set(Draft::post, &post);
        assert_eq!(
            why(his.insert()).await,
            "`DraftFactory` makes rows of one tenant, and `post_id` points to one of another"
        );

        let memo = MemoFactory::new().set(Memo::post, &post).insert().await?;
        assert_eq!(memo.org_id, ada.org_id);
        let his = MemoFactory::new().set(Memo::org_id, bo.org_id);
        assert_eq!(
            why(his.set(Memo::post, &post).insert()).await,
            "`MemoFactory` makes rows of one tenant, and `post_id` points to one of another"
        );
        // Each says the field, which is what is written.
        let moved = MemoFactory::new().set(Memo::post, &post);
        let moved = moved.each(|memo, _| memo.set(Memo::post_id, Uuid::nil()));
        assert_eq!(
            why(moved.insert()).await,
            "`MemoFactory`: a row says another `post_id` than the parent it is made with: give the \
             parent, `.set(Memo::post, …)` or `.among(…)`"
        );
        assert_eq!(
            why(LoneMemoFactory::new().insert()).await,
            "`LoneMemoFactory` cannot say the `org_id` of its rows: write `.set(Memo::org_id, …)`, \
             or give it a parent that has one"
        );
        Ok(())
    });
    made.await.expect("each says so");
    assert!(
        lab.is(
            "NOT EXISTS (SELECT FROM draft d JOIN press.user u ON u.id = d.user_id
                JOIN press.post p ON p.id = d.post_id WHERE p.org_id <> u.org_id)"
        )
        .await
    );
}

/// A tenant that is itself of one.
#[entity]
struct Site {
    id: Uuid,
    #[column(tenant)]
    org_id: Uuid,
    org: BelongsTo<Org>,
}

#[entity]
struct Room {
    id: Uuid,
    #[column(tenant)]
    site_id: Uuid,
    site: BelongsTo<Site>,
}

#[factory(Site, org = OrgFactory)]
struct SiteFactory;

impl SiteFactory {
    fn definition(_: &mut Fake) -> NewSite {
        NewSite {}
    }
}

#[factory(Room, site = SiteFactory)]
struct RoomFactory;

impl RoomFactory {
    fn definition(_: &mut Fake) -> NewRoom {
        NewRoom {}
    }
}

#[tokio::test]
async fn a_tenant_may_be_of_a_tenant() {
    let mut lab = Lab::holding(press()).await;
    lab.execute(
        "CREATE TABLE site (id uuid PRIMARY KEY, org_id uuid NOT NULL REFERENCES press.org);
         CREATE TABLE room (id uuid PRIMARY KEY, site_id uuid NOT NULL REFERENCES site)",
    )
    .await;
    let made = lab.made(async {
        let rooms = RoomFactory::new().insert_many(3).await?;
        assert!(rooms.iter().all(|room| room.site_id == rooms[0].site_id));
        let site = SiteFactory::new().insert().await?;
        let room = RoomFactory::new().set(Room::site, &site).insert().await?;
        assert_eq!(room.site_id, site.id);
        Ok(())
    });
    made.await.expect("they are made");
    assert!(lab.is("(SELECT count(*) FROM press.org) = 2").await);
}

#[factory(Project)]
struct ProjectFactory;

impl ProjectFactory {
    fn definition(_: &mut Fake) -> NewProject {
        NewProject {}
    }
}

#[factory(Person)]
struct PersonFactory;

impl PersonFactory {
    fn definition(fake: &mut Fake) -> NewPerson {
        NewPerson { name: fake.name() }
    }
}

#[factory(Membership, project = ProjectFactory, person = PersonFactory)]
struct MembershipFactory;

impl MembershipFactory {
    fn definition(_: &mut Fake, project: &Project, person: &Person) -> NewMembership {
        NewMembership {
            project_id: project.id,
            person_id: person.id,
            role: 2,
        }
    }
}

#[tokio::test]
async fn rows_a_factory_links_are_linked_already_to_attach() {
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    let made = lab.made(async {
        let projects = Repo::<Project>::unscoped().all().await?;
        let people = Repo::<Person>::unscoped().limit(3).all().await?;
        let links = MembershipFactory::new().among(&projects).among(&people);
        assert_eq!(links.insert_many(6).await?.len(), 6);
        let everyone = Repo::<Project>::unscoped().attach(Project::guests, 1, 1..=4_i64);
        everyone.await
    });
    let links = made.await.expect("each project has three guests");
    let there = |link: &Insertion<_>| matches!(link, Insertion::Existing(_));
    assert_eq!(
        links.iter().map(there).collect::<Vec<_>>(),
        [true, true, true, false]
    );
}
