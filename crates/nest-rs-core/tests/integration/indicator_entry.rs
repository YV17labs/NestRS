//! Covers `src/indicator_entry.rs`: what a module attaches of the check of what it opened.

use nest_rs_core::{
    App, Container, ContainerBuilder, Discovery, IndicatorEntry, IndicatorFuture, Module,
    ProbeKind, Registering, module,
};

/// What the module below opens.
struct Pool {
    answers: bool,
}

fn asked(container: &Container) -> IndicatorFuture<'_> {
    Box::pin(async {
        let pool = container.get::<Pool>().expect("the module opens it");
        anyhow::ensure!(pool.answers, "the pool answers nothing");
        Ok(())
    })
}

struct PoolModule;

impl Module for PoolModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        [ProbeKind::Readiness, ProbeKind::Startup]
            .into_iter()
            .fold(builder, |builder, kind| {
                builder.provide_meta(IndicatorEntry::new::<Self>("pool", kind, asked))
            })
    }
}

#[module(imports = [PoolModule])]
struct Importing;

#[module(imports = [Importing, PoolModule])]
struct Diamond;

#[tokio::test]
async fn an_entry_is_read_back_with_the_module_that_attached_it() {
    for answers in [true, false] {
        let app = App::builder()
            .provide(Pool { answers })
            .module::<Diamond>()
            .build()
            .await
            .expect("it boots");
        let entries = Discovery::new(app.container()).meta::<IndicatorEntry>();
        let said: Vec<_> = entries
            .iter()
            .map(|entry| &entry.meta)
            .map(|entry| (entry.name().as_ref(), entry.kind(), entry.origin()))
            .collect();
        let origin = std::any::type_name::<PoolModule>();
        assert_eq!(
            said,
            [
                ("pool", ProbeKind::Readiness, origin),
                ("pool", ProbeKind::Startup, origin),
            ],
            "once for one resource, however many modules import what opens it"
        );
        for entry in entries.iter() {
            let ran = (entry.meta.run())(app.container()).await;
            assert_eq!(ran.is_ok(), answers);
        }
    }
}
