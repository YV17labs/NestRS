//! Covers what `#[expose(graphql)]` makes of a row: the object it is of the schema, and to whom each
//! of its columns answers.

use std::sync::Arc;

use async_graphql::{
    ComplexObject, Context, EmptySubscription, Object, PathSegment, Schema, SchemaBuilder,
};
use nest_rs_authz::__private::{RowRules, install_ability};
use nest_rs_authz::Read;
use nest_rs_orm::__private::Expose;
use nest_rs_orm_macros::entity;
use serde_json::{Value as Json, json, to_value};

use crate::blog::ability;
use crate::exposure::{
    Copy, ExposedPiece, ExposedSample, Piece, Sample, Sequel, Writer, piece, sample, under,
};

struct Query;

#[Object]
impl Query {
    async fn sample(&self) -> ExposedSample {
        sample().expose()
    }

    async fn piece(&self) -> ExposedPiece {
        piece().expose()
    }

    /// One another caller was answered, kept.
    async fn kept(&self, ctx: &Context<'_>) -> ExposedPiece {
        ctx.data_unchecked::<ExposedPiece>().clone()
    }

    async fn ticket(&self) -> ExposedTicket {
        Ticket { id: 7, price: 40 }.expose()
    }
}

struct Mutation;

#[Object]
impl Mutation {
    async fn piece(&self) -> ExposedPiece {
        piece().expose()
    }
}

/// An app adds a field of its own, and says what one of them weighs.
#[entity]
#[expose(graphql, complex)]
struct Ticket {
    #[expose]
    id: i64,
    #[expose(complexity = 7)]
    price: i64,
}

#[ComplexObject]
impl ExposedTicket {
    async fn price_with_tax(&self) -> i64 {
        self.price * 12 / 10
    }
}

fn schema() -> SchemaBuilder<Query, Mutation, EmptySubscription> {
    Schema::build(Query, Mutation, EmptySubscription)
}

/// What `asked` is answered where `rules` are its caller's, and what each refusal says of which
/// field.
async fn answered(
    rules: impl FnOnce(&mut RowRules<'_>),
    schema: SchemaBuilder<Query, Mutation, EmptySubscription>,
    asked: &str,
) -> (Json, Vec<(String, String)>) {
    let schema = schema.finish();
    let answer = install_ability(Arc::new(ability(rules)), schema.execute(asked)).await;
    let refused = answer.errors.iter().map(|refused| {
        let code = refused
            .extensions
            .as_ref()
            .and_then(|said| said.get("code"));
        let path = refused.path.iter().map(|part| match part {
            PathSegment::Field(name) => name.clone(),
            PathSegment::Index(place) => place.to_string(),
        });
        let path: Vec<_> = path.collect();
        (
            path.join("."),
            code.map_or_else(String::new, ToString::to_string),
        )
    });
    let refused = refused.collect();
    let data = answer.data.into_json().expect("an answer is JSON");
    (data, refused)
}

fn every_row(rules: &mut RowRules<'_>) {
    rules.can(Read, (Sample, Piece, Writer));
    rules.can(Read, (Copy, Sequel, Ticket));
}

#[test]
fn an_exposed_row_is_an_object_of_its_exposed_fields_and_no_other() {
    let sdl = schema().finish().sdl();
    assert_eq!(
        sdl.trim_end(),
        include_str!("graphql/schema.graphql").trim_end()
    );
}

/// Each field says on GraphQL what its key does in a body: an enum alone has a word of its own.
#[tokio::test]
async fn a_row_says_the_same_on_graphql_as_on_every_other_edge() {
    let asked = "{ sample { id parentId type text said tiny small int big flag real double decimal
        instant day hour local ip mood email badge badges ids tags home { street city }
        away { street city } work { street city } preferences { theme } doubleInt } }";
    let (read, refused) = answered(every_row, schema(), asked).await;
    assert_eq!(refused, []);
    let mut written = under(every_row, || to_value(sample().expose()).expect("a row")).await;
    let written = written.as_object_mut().expect("an object");
    written.insert("mood".into(), json!("VERY_SAD"));
    let read = read["sample"].as_object().expect("an object");
    assert_eq!(read.len(), written.len());
    for (key, value) in written {
        let field = match key.as_str() {
            "parent_id" => "parentId",
            "double_int" => "doubleInt",
            key => key,
        };
        assert_eq!(&read[field], value, "{field}");
    }
}

const PIECE: &str = "{ id title writer { id name } copies { id } next { id } }";

#[tokio::test]
async fn what_a_row_embeds_is_a_field_of_it() {
    let (read, refused) = answered(every_row, schema(), &format!("{{ piece {PIECE} }}")).await;
    assert_eq!(refused, []);
    let whole = under(every_row, || to_value(piece().expose()).expect("a row"));
    assert_eq!(read["piece"], whole.await);
}

/// Every field of a row asks whom it was judged for, how many rows it embeds included.
#[tokio::test]
async fn no_field_of_a_row_answers_another_than_the_one_it_was_judged_for() {
    let kept = under(every_row, || piece().expose()).await;
    for (field, asked) in [
        ("id", "id"),
        ("title", "title"),
        ("writer", "writer { __typename }"),
        ("copies", "copies { __typename }"),
        ("next", "next { id }"),
    ] {
        let schema = schema().data(kept.clone());
        let asked = format!("{{ kept {{ {asked} }} }}");
        let (_, refused) = answered(every_row, schema, &asked).await;
        let expected = (format!("kept.{field}"), "\"INTERNAL\"".to_owned());
        assert_eq!(refused, [expected], "{asked}");
    }
}

/// A write names the row it wrote, and nothing else of one its caller may no longer read.
#[tokio::test]
async fn a_row_out_of_reach_answers_its_key_to_the_reply_of_a_mutation_alone() {
    let embedded = |rules: &mut RowRules<'_>| rules.can(Read, (Writer, Copy, Sequel));
    for operation in ["query", "mutation"] {
        for (field, asked) in [
            ("id", "id"),
            ("title", "title"),
            ("copies", "copies { id }"),
        ] {
            let asked = format!("{operation} {{ piece {{ {asked} }} }}");
            let (read, refused) = answered(embedded, schema(), &asked).await;
            if (operation, field) == ("mutation", "id") {
                assert_eq!((read, refused), (json!({ "piece": { "id": 7 } }), vec![]));
                continue;
            }
            let expected = (format!("piece.{field}"), "\"FORBIDDEN\"".to_owned());
            assert_eq!(refused, [expected], "{asked}");
        }
    }
}

#[tokio::test]
async fn an_app_adds_a_field_to_the_object_and_weighs_one_of_the_row_s() {
    let (read, refused) = answered(every_row, schema(), "{ ticket { price priceWithTax } }").await;
    assert_eq!(refused, []);
    assert_eq!(
        read,
        json!({ "ticket": { "price": 40, "priceWithTax": 48 } })
    );
    // One of the root field, and one of each.
    let asked = "{ ticket { id price } }";
    let (_, refused) = answered(every_row, schema().limit_complexity(9), asked).await;
    assert_eq!(refused, []);
    let (_, refused) = answered(every_row, schema().limit_complexity(8), asked).await;
    assert_eq!(refused.len(), 1);
}
