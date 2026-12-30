//! What a number is rounded to, as the server has it.

use sea_orm::ConnectionTrait as _;

use crate::column_size::Draws;
use crate::harness::holding;

#[tokio::test]
async fn a_number_is_rounded_as_the_server_rounds_it() {
    let mut draws = Draws(2);
    let mut asked = Vec::new();
    let mut halves = 0;
    for _ in 0..4_000 {
        let held = draws.number();
        let places = held.scale().saturating_sub(draws.under(4));
        let rounded = held.round(places);
        assert!(rounded.scale() <= places, "{held} at {places}: {rounded}");
        halves += usize::from(rounded != held && held.to_string().ends_with('5'));
        asked.push(format!("({held}, {places}, {rounded})"));
    }
    assert!(halves > 50, "a half is drawn: {halves}");
    let database = holding("").await;
    let told = format!(
        "SELECT concat_ws(' ', held, 'at', places, 'told', rounded) AS told \
         FROM (VALUES {}) AS drawn (held, places, rounded) WHERE round(held, places) <> rounded",
        asked.join(", ")
    );
    let told = sea_orm::Statement::from_string(sea_orm::DbBackend::Postgres, told);
    let rows = database.connection().query_all_raw(told).await;
    let rows = rows.expect("the server's answer").into_iter();
    let told: Vec<String> = rows
        .map(|row| row.try_get("", "told").expect("a line"))
        .collect();
    assert_eq!(told, Vec::<String>::new());
}
