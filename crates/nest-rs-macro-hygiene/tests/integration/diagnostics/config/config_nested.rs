//! `#[config]` holds each field to the rules its type declares, as `#[input]` does.

use nest_rs::config::config;

#[config(namespace = "kiln")]
#[derive(Clone, Debug, Default)]
pub struct KilnConfig {
    #[validate(nested)]
    pub name: String,
}

fn main() {}
