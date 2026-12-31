//! A seeder says no order, and the rows it writes.

use nest_rs_orm::__private::{Seeder, seeder};

#[seeder(after = UsersSeeder)]
struct PostsSeeder;

impl Seeder for PostsSeeder {
    async fn seed(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[seeder]
struct UsersSeeder;

fn main() {}
