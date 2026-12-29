//! One trait object has one provider. Two bound in one list never booted: the
//! duplicate named the one module twice, and neither binding.

use nest_rs::core::{injectable, module};

trait Bridge: Send + Sync {}

#[injectable]
#[derive(Default)]
struct Wooden;

impl Bridge for Wooden {}

#[injectable]
#[derive(Default)]
struct Stone;

impl Bridge for Stone {}

#[module(providers = [Wooden as dyn Bridge, Stone as dyn Bridge])]
struct TwoBridgesModule;

fn main() {}
