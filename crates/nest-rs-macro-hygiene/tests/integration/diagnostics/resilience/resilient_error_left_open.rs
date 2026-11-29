//! An error nothing fixes — an `impl Error` the body, a key or a fallback
//! leaves open — is rustc's `E0283`, naming the parameter to annotate: at the
//! body's first `Ok`, sent once or again, under a token or not, and at the
//! fallback's name under one. The probe reading the error's own problem adds no
//! error of its own.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::resilience::{ResilienceError, ResiliencePolicy, resilient};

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
    async fn recounted(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        Ok(parcel.len())
    }

    #[resilient(carrier, cancel = token)]
    async fn cancellable(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        if token.is_cancelled() {
            return Ok(0);
        }
        Ok(parcel.len())
    }

    #[resilient(carrier, idempotent, cancel = token)]
    async fn recancellable(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        if token.is_cancelled() {
            return Ok(0);
        }
        Ok(parcel.len())
    }

    #[resilient(carrier, fallback = stubbed)]
    async fn fallen(
        &self,
        parcel: String,
    ) -> Result<usize, ResilienceError<impl std::error::Error + use<>>> {
        Ok(parcel.len())
    }

    async fn stubbed<E: std::error::Error + 'static>(
        &self,
        _parcel: String,
        _error: ResilienceError<E>,
    ) -> Result<usize, ResilienceError<E>> {
        Ok(0)
    }
}

fn main() {}
