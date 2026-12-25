//! `view` takes the view the layer's `impl` names, a type: a string is refused
//! naming the key and what it takes, never with the parser's own tokens.

use nest_rs::core::{Layer, interceptor};

#[interceptor(stage = unit, view = "http")]
#[derive(Layer)]
struct AuditInterceptor;

fn main() {}
