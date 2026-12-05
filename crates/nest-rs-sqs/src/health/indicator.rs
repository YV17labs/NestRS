//! The instance's indicator: `GetQueueUrl` for every queue its client
//! reached, under the crate's name and the instance's — `sqs`, `sqs:billing`.

use std::borrow::Cow;

use nest_rs_core::{Container, ContainerBuilder, Instance, Module};
use nest_rs_health::{IndicatorEntry, IndicatorFuture, ProbeKind};
use tokio::task::JoinSet;

use crate::SqsClient;

/// `builder` with the instance `I`'s indicator on the readiness and startup
/// probes, attached by `M`, the module opening its client — so an app
/// importing `HealthModule` checks it, and liveness never waits on it: an SQS
/// outage is no reason to restart the process.
pub(crate) fn register<I: Instance, M: Module>(builder: ContainerBuilder) -> ContainerBuilder {
    let name = name::<I>();
    builder
        .provide_meta(IndicatorEntry::new::<M>(
            name.clone(),
            ProbeKind::Readiness,
            reached::<I>,
        ))
        .provide_meta(IndicatorEntry::new::<M>(
            name,
            ProbeKind::Startup,
            reached::<I>,
        ))
}

/// The probe body's key for the instance `I`: the crate owning the client,
/// then `:` and the instance's name for a named one.
fn name<I: Instance>() -> Cow<'static, str> {
    if I::NAME.is_empty() {
        Cow::Borrowed("sqs")
    } else {
        Cow::Owned(format!("sqs:{}", I::NAME))
    }
}

/// Ask SQS again for every queue the instance `I`'s client reached — a
/// worker's, with their dead-letter queues, from its boot; a producer's from
/// its first push — side by side, each within the client's budget and the
/// whole within the indicator's timeout.
fn reached<I: Instance>(container: &Container) -> IndicatorFuture<'_> {
    Box::pin(async move {
        let client = SqsClient::<I>::of(container, "the SQS indicator")?;
        let mut asked = JoinSet::new();
        for queue in client.reached() {
            let client = client.clone();
            asked.spawn(async move { client.resolve(&queue).await });
        }
        while let Some(answered) = asked.join_next().await {
            answered??;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use nest_rs_core::Unnamed;

    use super::*;

    #[nest_rs_core::instance]
    struct Billing;

    #[test]
    fn the_default_instance_answers_under_the_crate_s_name_and_a_named_one_after_it() {
        assert_eq!(name::<Unnamed>(), "sqs");
        assert_eq!(name::<Billing>(), "sqs:billing");
    }
}
