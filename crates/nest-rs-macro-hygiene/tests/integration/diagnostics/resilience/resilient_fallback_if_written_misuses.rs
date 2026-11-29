//! A misuse of each shape under a fallback, its filter written: an answer that
//! is no `Result<T, ResilienceError<E>>`, an error that is no
//! `std::error::Error`, a fallback answering another type, one whose type
//! parameter nothing fixes, and an attempt consuming an argument the fallback
//! is handed. Each is refused as it is with the filter left out, and the
//! filter adds no error of its own.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::resilience::{ResilienceError, ResiliencePolicy, resilient};

#[derive(Debug)]
struct CarrierDown;

impl std::fmt::Display for CarrierDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the carrier did not answer")
    }
}

impl std::error::Error for CarrierDown {}

#[derive(Debug)]
struct Declined;

type Answer<T = ()> = Result<T, ResilienceError<CarrierDown>>;

#[injectable]
struct ShipmentsService {
    #[inject]
    carrier: Arc<ResiliencePolicy>,
}

async fn send(order: String) -> Result<usize, CarrierDown> {
    Ok(order.len())
}

impl ShipmentsService {
    async fn stale(&self, _error: ResilienceError<CarrierDown>) -> Answer<String> {
        Ok(String::new())
    }

    #[resilient(carrier, fallback = stale, fallback_if = |_| true)]
    async fn own_error(&self) -> Result<String, CarrierDown> {
        Ok(String::new())
    }

    async fn held(
        &self,
        error: ResilienceError<Declined>,
    ) -> Result<(), ResilienceError<Declined>> {
        Err(error)
    }

    #[resilient(carrier, fallback = held, fallback_if = |_| true)]
    async fn weigh(&self) -> Result<(), ResilienceError<Declined>> {
        Err(Declined)
    }

    #[resilient(carrier, fallback = stale, fallback_if = |_| true)]
    async fn ship(&self) -> Answer<usize> {
        Err(CarrierDown)
    }

    async fn zoned_stale<T: Default>(&self, _zone: &str, _error: ResilienceError<CarrierDown>) -> Answer {
        drop(T::default());
        Ok(())
    }

    #[resilient(carrier, fallback = zoned_stale, fallback_if = |_| true)]
    async fn zoned(&self, zone: &str) -> Answer {
        drop(zone.len());
        Err(CarrierDown)
    }

    async fn queued(&self, order: String, _error: ResilienceError<CarrierDown>) -> Answer<usize> {
        Ok(order.len())
    }

    #[resilient(carrier, fallback = queued, fallback_if = |_| true)]
    async fn sent(&self, order: String) -> Answer<usize> {
        send(order).await
    }
}

fn main() {}
