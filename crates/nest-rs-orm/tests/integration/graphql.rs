//! Covers what `#[expose(graphql)]` makes of a row: the object it is of the schema, and to whom each
//! of its columns answers.

use std::sync::Arc;

use async_graphql::{
    ComplexObject, Context, EmptyMutation, EmptySubscription, Interface, Object, PathSegment,
    Schema, SchemaBuilder, SimpleObject, Union,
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
        ticket().expose()
    }
}

struct Mutation;

#[Object]
impl Mutation {
    async fn piece(&self) -> ExposedPiece {
        piece().expose()
    }

    async fn ticket(&self) -> ExposedTicket {
        ticket().expose()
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

fn ticket() -> Ticket {
    Ticket { id: 7, price: 40 }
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
    for asked in [
        "__typename",
        "id",
        "title",
        "writer { __typename }",
        "copies { __typename }",
        "next { id }",
    ] {
        let schema = schema().data(kept.clone());
        let asked = format!("{{ kept {{ {asked} }} }}");
        let (_, refused) = answered(every_row, schema, &asked).await;
        let expected = ("kept".to_owned(), "\"INTERNAL\"".to_owned());
        assert_eq!(refused, [expected], "{asked}");
    }
}

/// A write names the row it wrote, and nothing else of one its caller may no longer read.
#[tokio::test]
async fn a_row_out_of_reach_answers_its_key_to_the_reply_of_a_mutation_alone() {
    let embedded = |rules: &mut RowRules<'_>| rules.can(Read, (Writer, Copy, Sequel));
    for operation in ["query", "mutation"] {
        for (field, asked) in [
            ("__typename", "__typename"),
            ("id", "id"),
            ("title", "title"),
            ("copies", "copies { id }"),
        ] {
            let asked = format!("{operation} {{ piece {{ {asked} }} }}");
            let (read, refused) = answered(embedded, schema(), &asked).await;
            let at = match (operation, field) {
                ("mutation", "__typename") => {
                    assert_eq!(read, json!({ "piece": { "__typename": "Piece" } }));
                    assert_eq!(refused, []);
                    continue;
                }
                ("mutation", "id") => {
                    assert_eq!((read, refused), (json!({ "piece": { "id": 7 } }), vec![]));
                    continue;
                }
                ("mutation", field) => format!("piece.{field}"),
                _ => "piece".to_owned(),
            };
            assert_eq!(refused, [(at, "\"FORBIDDEN\"".to_owned())], "{asked}");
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

/// async-graphql asks no guard of what an app adds, and the row answers for it.
#[tokio::test]
async fn a_field_an_app_adds_answers_as_the_row_does() {
    let none = |_: &mut RowRules<'_>| {};
    for (asked, answer, refused_at) in [
        ("{ ticket { priceWithTax } }", Json::Null, "ticket"),
        (
            "mutation { ticket { id priceWithTax } }",
            Json::Null,
            "ticket.priceWithTax",
        ),
        (
            "mutation { ticket { id } }",
            json!({ "ticket": { "id": 7 } }),
            "",
        ),
    ] {
        let (read, refused) = answered(none, schema(), asked).await;
        let expected =
            (!refused_at.is_empty()).then(|| (refused_at.to_owned(), "\"FORBIDDEN\"".to_owned()));
        assert_eq!(refused, Vec::from_iter(expected), "{asked}");
        if refused_at.is_empty() {
            assert_eq!(read, answer);
        }
    }
}

/// What an app makes of rows: one of several kinds, by what they share, or beside fields of its own.
#[derive(Union)]
enum Found {
    Piece(ExposedPiece),
    Ticket(ExposedTicket),
}

#[derive(Interface)]
#[graphql(field(name = "id", ty = "&i64"))]
enum Numbered {
    Ticket(ExposedTicket),
}

#[derive(SimpleObject)]
struct Bill {
    #[graphql(flatten)]
    ticket: ExposedTicket,
    paid: bool,
}

struct Made;

#[Object]
impl Made {
    async fn found(&self) -> Vec<Found> {
        let ticket = Found::Ticket(ticket().expose());
        vec![Found::Piece(piece().expose()), ticket]
    }

    async fn numbered(&self) -> Vec<Numbered> {
        vec![Numbered::Ticket(ticket().expose())]
    }

    async fn bill(&self) -> Bill {
        let ticket = ticket().expose();
        Bill { ticket, paid: true }
    }
}

#[tokio::test]
async fn a_row_answers_alike_whatever_an_app_makes_of_it() {
    let schema = Schema::build(Made, EmptyMutation, EmptySubscription).finish();
    let schema = &schema;
    let asked_by = async |rules: fn(&mut RowRules<'_>), asked: &str| {
        let answer = install_ability(Arc::new(ability(rules)), schema.execute(asked)).await;
        let codes = answer.errors.iter().map(|refused| {
            let said = refused.extensions.as_ref();
            said.and_then(|said| said.get("code"))
                .map(ToString::to_string)
        });
        let codes: Vec<_> = codes.collect();
        (answer.data.into_json().expect("an answer is JSON"), codes)
    };
    let all = "{ found { ... on Piece { id title } ... on Ticket { priceWithTax } } }";
    let named = "{ found { ... on Piece { __typename } ... on Ticket { __typename } } }";
    let shared = "{ numbered { id } }";
    let kinds = "{ numbered { ... on Ticket { price } } }";
    let beside = "{ bill { id priceWithTax paid } }";
    for (asked, answer) in [
        (
            all,
            json!({ "found": [{ "id": 7, "title": "Q3" }, { "priceWithTax": 48 }] }),
        ),
        (
            named,
            json!({ "found": [{ "__typename": "Piece" }, { "__typename": "Ticket" }] }),
        ),
        (shared, json!({ "numbered": [{ "id": 7 }] })),
        (kinds, json!({ "numbered": [{ "price": 40 }] })),
        (
            beside,
            json!({ "bill": { "id": 7, "priceWithTax": 48, "paid": true } }),
        ),
    ] {
        assert_eq!(
            asked_by(every_row, asked).await,
            (answer, vec![]),
            "{asked}"
        );
        let (read, codes) = asked_by(|_| {}, asked).await;
        assert!(!codes.is_empty(), "{asked}");
        assert!(
            codes
                .iter()
                .all(|code| code.as_deref() == Some("\"FORBIDDEN\"")),
            "{asked}: {codes:?}"
        );
        let read = read.to_string();
        for value in ["7", "Q3", "40", "48", "Piece", "Ticket"] {
            assert!(!read.contains(value), "{asked}: {read}");
        }
    }
}
