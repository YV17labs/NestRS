//! A provider held by value would be a second one, built by its own `Default`: a
//! guard with an empty list, a service no module configured. It is refused at the
//! field, bare or in an `Option`, once whatever the host's scope, and rustc adds
//! nothing where the provider or its host has no `Default`.

use std::sync::Arc;

use nest_rs::core::injectable;

#[injectable]
#[derive(Default)]
struct AllowList {
    hosts: Vec<String>,
}

#[injectable]
struct Audit {
    #[inject]
    allowed: Arc<AllowList>,
}

#[injectable]
struct PaymentsService {
    #[inject]
    injected: Arc<AllowList>,
    allowed: AllowList,
    audit: Audit,
    spare: Option<Audit>,
}

#[injectable]
struct InvoicesService {
    audit: Audit,
}

#[injectable(scope = request)]
struct Basket {
    allowed: AllowList,
}

#[injectable(scope = transient)]
struct Draft {
    #[inject]
    injected: Arc<AllowList>,
    allowed: AllowList,
}

fn main() {}
