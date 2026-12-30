//! An app of several languages: English, French with its Canadian variant, and
//! Polish, whose numbers take a form of their own.

use nest_rs::i18n::{Locale, t};
use nest_rs::prelude::*;

/// A module listing nothing: its crate's files alone bring what it runs on.
#[module]
pub struct OrdersModule;

/// Every kind of sentence, in `locale` or the reader's language.
pub fn said(locale: Option<Locale>, id: &str, count: usize) -> [String; 3] {
    [
        t!("orders.greeting", locale = locale).to_owned(),
        t!("orders.confirmed", id, locale = locale),
        t!("orders.items", count, locale = locale),
    ]
}
