//! The boot of an app of several languages, bare and pinned.

use std::any::TypeId;

use nest_rs_core::{App, Module, inventory, module};
use nest_rs_i18n::__private::Locales;
use nest_rs_i18n::{I18nConfig, I18nModule, Locale, current_locale};

/// Stands for a crate whose modules each say its languages.
macro_rules! speaks {
    ($module:ident, $krate:literal, $languages:expr) => {
        #[module(imports = [I18nModule])]
        struct $module;

        inventory::submit! {
            Locales {
                module: || TypeId::of::<$module>(),
                krate: $krate,
                languages: &$languages,
            }
        }
    };
}

speaks!(OrdersModule, "features", ["en", "fr", "fr-CA"]);
speaks!(AudioModule, "audio", ["en"]);
speaks!(GermanModule, "german", ["de", "fr"]);

async fn refused<M: Module + 'static>() -> String {
    match App::builder().module::<M>().build().await {
        Ok(_) => panic!("the app boots"),
        Err(why) => format!("{why:#}"),
    }
}

#[tokio::test]
async fn an_app_speaks_the_languages_of_the_crates_it_imports_and_english_by_default() {
    App::builder()
        .module::<OrdersModule>()
        .build()
        .await
        .unwrap();
    assert_eq!(Locale::matching("fr-CA").unwrap().as_str(), "fr-CA");
    assert_eq!(Locale::matching("fr-BE").unwrap().as_str(), "fr");
    assert_eq!(
        Locale::matching("de"),
        None,
        "`german` is linked, never imported"
    );
    assert_eq!(current_locale().as_str(), "en");
}

#[tokio::test]
async fn a_pinned_default_is_spoken_to_whom_asks_for_none() {
    #[module(imports = [
        OrdersModule,
        I18nModule::for_root(I18nConfig { default_locale: Some("fr".into()) }),
    ])]
    struct FrenchModule;

    App::builder()
        .module::<FrenchModule>()
        .build()
        .await
        .unwrap();
    assert_eq!(current_locale().as_str(), "fr");
}

#[tokio::test]
async fn an_app_whose_default_nobody_could_tell_does_not_boot() {
    let why = refused::<GermanModule>().await;
    assert!(
        why.contains("the app speaks `de`, `fr`, and none is its default"),
        "{why}"
    );
}

#[tokio::test]
async fn a_crate_lacking_a_language_the_app_speaks_does_not_boot() {
    #[module(imports = [OrdersModule, AudioModule])]
    struct AppModule;

    let why = refused::<AppModule>().await;
    assert!(
        why.contains(
            "`audio` says nothing in `fr`, which `features` speaks: write its `locales/fr.toml`"
        ),
        "{why}"
    );
}
