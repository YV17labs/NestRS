//! A factory makes rows of its entity alone, and is told what its columns hold.

use nest_rs_orm::__private::{Fake, factory};
use nest_rs_orm_macros::entity;

#[entity]
struct Post {
    id: i64,
    title: String,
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

fn main() {}
