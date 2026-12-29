//! A sentence in each language, and the boot that makes the app speak it.

use nest_rs::i18n::{Locale, current_locale, t};
use nest_rs::testing::{TestApp, locale};
use nest_rs_i18n_fixture::{OrdersModule, said};

#[test]
fn a_sentence_is_said_in_the_language_its_call_names() {
    for (tag, count, sentences) in [
        (
            "en",
            1,
            [
                "Hello.",
                "Your order 42 is confirmed.",
                "1 item in your cart.",
            ],
        ),
        (
            "en",
            3,
            [
                "Hello.",
                "Your order 42 is confirmed.",
                "3 items in your cart.",
            ],
        ),
        (
            "fr",
            0,
            [
                "Bonjour.",
                "Votre commande 42 est confirmée.",
                "Votre panier est vide.",
            ],
        ),
        // What `fr-CA.toml` leaves out, `fr.toml` says.
        (
            "fr-CA",
            1,
            [
                "Allô.",
                "Votre commande 42 est confirmée.",
                "1 article dans votre panier.",
            ],
        ),
        (
            "pl",
            3,
            ["Cześć.", "Zamówienie 42 potwierdzone.", "3 przedmioty"],
        ),
        (
            "pl",
            5,
            ["Cześć.", "Zamówienie 42 potwierdzone.", "5 przedmiotów"],
        ),
    ] {
        assert_eq!(
            said(Some(locale(tag)), "42", count),
            sentences,
            "{tag}, {count}"
        );
    }
}

#[test]
fn a_value_holding_a_name_is_said_as_it_is() {
    let [_, confirmed, _] = said(Some(locale("en")), "%{id} {id} %{count}", 1);
    assert_eq!(confirmed, "Your order %{id} {id} %{count} is confirmed.");
}

#[test]
fn a_sentence_with_no_value_is_the_file_s_own_text() {
    let greeting: &'static str = t!("orders.greeting", locale = locale("fr"));
    assert_eq!(greeting, "Bonjour.");
}

#[test]
fn a_sentence_inside_another_follows_it_and_so_does_a_language_of_none() {
    let reader = locale("fr");
    let nested = t!(
        "orders.confirmed",
        id = t!("orders.greeting", locale = reader),
        locale = reader
    );
    assert_eq!(nested, "Votre commande Bonjour. est confirmée.");
    assert_eq!(
        t!("orders.greeting", locale = None::<Locale>),
        "Hello.",
        "the reader's"
    );
}

#[tokio::test]
async fn a_crate_holding_sentences_speaks_them_importing_nothing() {
    assert_eq!(Locale::matching("fr"), None, "nothing booted");
    TestApp::for_module::<OrdersModule>()
        .await
        .expect("the module boots");
    let read = |tag| Locale::matching(tag).map(Locale::as_str);
    assert_eq!(read("fr-BE"), Some("fr"));
    assert_eq!(read("fr_ca"), Some("fr-CA"));
    assert_eq!(read("pl"), Some("pl"));
    assert_eq!(read("de"), None);
    assert_eq!(current_locale().as_str(), "en");
}
