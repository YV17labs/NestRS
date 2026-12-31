//! A factory makes rows of its entity alone, and is told what its columns hold and what its relations
//! point to.

use nest_rs_database::__private::BelongsTo;
use nest_rs_orm::__private::{Fake, factory};
use nest_rs_orm_macros::entity;

#[entity]
struct Post {
    id: i64,
    title: String,
}

#[entity]
struct User {
    id: i64,
    name: String,
}

#[entity]
struct Comment {
    id: i64,
    post_id: i64,
    post: BelongsTo<Post>,
}

#[factory(Post)]
struct PostFactory;

impl PostFactory {
    fn definition(fake: &mut Fake) -> NewPost {
        NewPost {
            title: fake.sentence(),
        }
    }

    fn three(self) -> Self {
        self.set(Post::title, 3)
    }
}

#[factory(Post)]
struct CountedFactory {
    count: usize,
}

#[factory]
struct AnyFactory;

/// Whose definition answers no row.
#[factory(Post)]
struct TitleFactory;

impl TitleFactory {
    fn definition(fake: &mut Fake) -> String {
        fake.sentence()
    }
}

/// Which says nothing of its rows.
#[factory(Post)]
struct SilentFactory;

#[factory(User)]
struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Fake) -> NewUser {
        NewUser { name: fake.name() }
    }
}

#[factory(Comment, post = PostFactory)]
struct CommentFactory;

impl CommentFactory {
    fn definition(_: &mut Fake, post: &Post) -> NewComment {
        NewComment { post_id: post.id }
    }

    fn on(self, post: &User) -> Self {
        self.set(Comment::post, post)
    }

    fn made(self) -> Self {
        self.set(Comment::post, UserFactory::new())
    }

    fn each_on(self, post: Post) -> Self {
        self.each(move |comment, _| comment.set(Comment::post, &post))
    }
}

/// Whose parent another entity's factory makes.
#[factory(Comment, post = UserFactory)]
struct ReplyFactory;

impl ReplyFactory {
    fn definition(_: &mut Fake) -> NewComment {
        NewComment { post_id: 1 }
    }
}

/// Whose definition reads another parent.
#[factory(Comment, post = PostFactory)]
struct NoteFactory;

impl NoteFactory {
    fn definition(_: &mut Fake, post: &User) -> NewComment {
        NewComment { post_id: post.id }
    }
}

fn main() {}
