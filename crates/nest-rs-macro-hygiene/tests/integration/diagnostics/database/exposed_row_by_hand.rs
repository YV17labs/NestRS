//! A row that goes out is made by its judgement alone: its proof is a private field no struct
//! literal supplies, and nothing reads one back.

mod post {
    use nest_rs_orm_macros::entity;

    #[entity]
    pub struct Post {
        #[expose]
        pub id: i64,
    }
}

fn invented() -> post::ExposedPost {
    post::ExposedPost { id: 7 }
}

fn main() {
    let _ = invented();
}
