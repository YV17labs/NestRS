//! `singular` and `plural` take a noun as a method spells it: a value that is no
//! string literal, a camelCase one and a hyphenated one are refused at the value.

use nest_rs::graphql::{crud, resolver};

#[resolver]
struct CountriesResolver;

#[crud(service = CountriesService, plural = countries)]
impl CountriesResolver {}

#[resolver]
struct CategoriesResolver;

#[crud(service = CategoriesService, plural = "blogCategories")]
impl CategoriesResolver {}

#[resolver]
struct TagsResolver;

#[crud(service = TagsService, singular = "blog-category")]
impl TagsResolver {}

fn main() {}
