//! The boot of an app of several languages, bare and pinned.

use std::any::TypeId;

use nest_rs_core::__private::{in_locale, said, sentences};
use nest_rs_core::{App, Module, inventory, module};
use nest_rs_i18n::__private::Locales;
use nest_rs_i18n::{I18nConfig, I18nModule, Locale, current_locale};
use nest_rs_testing::LogCapture;

/// Stands for a crate whose modules each say its languages.
macro_rules! speaks {
    ($module:ident, $krate:literal, $languages:expr) => {
        speaks!($module, $krate, $languages, []);
    };
    ($module:ident, $krate:literal, $languages:expr, $worded:expr) => {
        #[module(imports = [I18nModule])]
        pub(crate) struct $module;

        inventory::submit! {
            Locales {
                module: || TypeId::of::<$module>(),
                krate: $krate,
                languages: &$languages,
                other_names: &[],
                worded: &$worded,
            }
        }
    };
}

speaks!(OrdersModule, "features", ["en", "fr", "fr-CA"]);
speaks!(AudioModule, "audio", ["en"]);
speaks!(
    BlogModule,
    "blog",
    ["en", "fr", "pl"],
    [
        ("fr", "not found", "rien ici"),
        ("pl", "forbidden", "brak dostępu"),
        ("pl", "not here", "nie tutaj"),
    ]
);
speaks!(
    NewsModule,
    "news",
    ["en", "fr", "pl"],
    [("fr", "conflict", "chicane")]
);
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

#[tokio::test]
async fn an_app_words_the_framework_and_is_told_once_what_stays_in_english() {
    let logs = LogCapture::install();
    App::builder().module::<BlogModule>().build().await.unwrap();
    let said_in = |tag| {
        in_locale(Locale::matching(tag).unwrap(), || {
            said("not found").into_owned()
        })
    };
    assert_eq!(said_in("fr"), "rien ici", "over what ships");
    assert_eq!(said_in("pl"), "not found");

    let line = logs.expect_one(
        nest_rs_i18n::TARGET,
        "the framework's sentences are not all said in the app's languages",
    );
    let left = sentences().count() - 1;
    assert_eq!(line.field("in_english"), Some(format!("`pl` {left}")));
    assert_eq!(line.field("unknown").as_deref(), Some("`not here`"));
}

#[tokio::test]
async fn an_app_whose_framework_speaks_as_it_does_is_told_nothing() {
    let logs = LogCapture::install();
    App::builder()
        .module::<OrdersModule>()
        .build()
        .await
        .unwrap();
    let told = logs.events_at(tracing::Level::WARN);
    assert!(told.is_empty(), "{told:?}");
}

#[tokio::test]
async fn two_crates_wording_the_framework_in_one_language_do_not_boot() {
    #[module(imports = [BlogModule, NewsModule])]
    struct AppModule;

    let why = refused::<AppModule>().await;
    assert!(
        why.contains("`blog` and `news` both word the framework's sentences in `fr`"),
        "{why}"
    );
}
