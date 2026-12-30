//! A sentence in each language, and the boot that makes the app speak it.

use nest_rs::i18n::{Locale, current_locale, date, number, t};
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

/// The CLDR counts 1 below zero as 1, which a form written "an item" is not.
#[test]
fn a_number_below_zero_takes_the_form_every_sentence_says() {
    let left = |count: i64, tag| t!("orders.items", count, locale = locale(tag));
    assert_eq!(left(-1, "en"), "-1 items in your cart.");
    assert_eq!(left(-1, "fr"), "-1 articles dans votre panier.");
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

#[test]
fn a_number_and_a_date_are_written_in_the_language_of_their_sentence() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).expect("a day");
    let (total, day) = (number(1234.5).decimals(2), date(day));
    let due = |tag| t!("orders.total", total, day, locale = locale(tag));
    assert_eq!(due("en"), "1,234.50 € due by December 28, 2026.");
    assert_eq!(
        due("fr"),
        "1\u{202f}234,50 € à régler avant le 28 décembre 2026."
    );
}

/// Every handler's future is `Send`.
fn sent<T: Send>(future: T) -> T {
    future
}

#[tokio::test]
async fn a_value_may_be_awaited_and_may_fail_where_it_is_given() {
    async fn read(value: Result<u32, String>) -> Result<u32, String> {
        value
    }
    let ordered = |id: Result<u32, String>, count: Result<u32, String>| {
        sent(async move {
            let total = 3;
            let confirmed = t!("orders.confirmed", id = read(id).await?);
            let total = t!("orders.total", total, day = read(count.clone()).await?);
            let items = t!(
                "orders.items",
                count = read(count).await?,
                locale = locale("fr")
            );
            Ok::<_, String>([confirmed, total, items])
        })
    };
    let said = ordered(Ok(42), Ok(2)).await.expect("each is read");
    assert_eq!(
        said,
        [
            "Your order 42 is confirmed.",
            "3 € due by 2.",
            "2 articles dans votre panier.",
        ]
    );
    let refused = ordered(Ok(42), Err("no cart".into())).await;
    assert_eq!(refused.unwrap_err(), "no cart");
}

#[test]
fn a_count_is_written_in_the_digits_of_its_language() {
    let [.., items] = said(Some(locale("fr")), "42", 12_000);
    assert_eq!(items, "12\u{202f}000 articles dans votre panier.");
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
