//! An `Arc<…>` field without `#[inject]` would hold a `Default` in silence: an
//! empty config, a guard with an empty list. It is refused at the field, bare or
//! in an `Option`, in the words a provider held by value is.

use std::sync::Arc;

use nest_rs::core::injectable;

struct StripeConfig;

trait Mailer: Send + Sync {}

#[injectable]
struct PaymentsService {
    config: Arc<StripeConfig>,
    mailer: Option<Arc<dyn Mailer>>,
}

#[injectable(scope = request)]
struct Basket {
    config: Arc<StripeConfig>,
}

fn main() {}
