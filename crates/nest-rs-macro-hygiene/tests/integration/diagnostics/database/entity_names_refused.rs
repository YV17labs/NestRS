//! A name of the database holds letters, digits and `_`, 63 bytes at most, a derived one
//! included, names one column, and is none of those a statement gives. Every refusal of one entity
//! is said in one build.

use nest_rs_orm_macros::entity;

#[entity(table = "x y")]
pub struct Post {
    pub id: i64,
    #[column(name = "x y")]
    pub title: String,
    #[column(name = "")]
    pub body: String,
    pub nestrs_v: i64,
}

#[entity(table = "app.billing.invoice")]
pub struct Invoice {
    pub id: i64,
    pub an_amount_owed_by_the_customer_once_every_credit_note_is_deducted: i64,
}

#[entity]
pub struct AnAmountOwedByTheCustomerOnceEveryCreditNoteIsDeductedFromIt {
    pub id: i64,
}

#[entity]
pub struct Headline {
    pub id: i64,
    pub title: String,
    #[column(name = "title")]
    pub headline: String,
}

fn main() {}
