//! `#[config]` runs the rules of what each field holds, as `#[input]` does, and gives a rule no context.

use nest_rs::config::config;

pub struct Limits;

#[config(namespace = "kiln")]
#[validate(context = Limits)]
#[derive(Clone, Debug, Default)]
pub struct KilnConfig {
    #[validate(nested)]
    pub name: String,
}

fn main() {}
