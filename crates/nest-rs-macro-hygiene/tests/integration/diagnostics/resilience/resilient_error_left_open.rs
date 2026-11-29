//! An error nothing fixes — an `impl Error` the body, a key or a fallback
//! leaves open — is rustc's `E0283` at the body's `Ok`, naming the parameter to
//! annotate, sent once or again: the probe reading the error's own problem adds
//! no error of its own.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::resilience::{ResilienceError, ResiliencePolicy, resilient};

fn stocked(parcel: &str) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    Ok(parcel.parse::<usize>()?)
}

#[injectable]
struct ShipmentsService {
    #[inject]
    carrier: Arc<ResiliencePolicy>,
}

impl ShipmentsService {
    #[resilient(carrier)]
    async fn counted(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        Ok(parcel.len())
    }

    #[resilient(carrier, idempotent)]
    async fn stocked(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        Ok(stocked(&parcel)?)
    }
}

fn main() {}
