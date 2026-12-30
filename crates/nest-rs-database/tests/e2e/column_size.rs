//! What fits a column, as the server has it.

use nest_rs_database::__private::{ColumnSize, Decimal, Value, text_in_sql};
use sea_orm::ConnectionTrait as _;

use crate::harness::holding;

/// Whether a column of the type `of` keeps `held` as it is.
const KEEPS: &str = "\
CREATE FUNCTION keeps(held text, base text, of text) RETURNS boolean LANGUAGE plpgsql AS $$
DECLARE kept boolean;
BEGIN
    EXECUTE format('SELECT %L::%s = %L::%s', held, of, held, base) INTO kept;
    RETURN kept;
EXCEPTION WHEN numeric_value_out_of_range THEN
    RETURN false;
END $$";

/// SplitMix64: what is drawn is the same on every run.
pub(crate) struct Draws(pub(crate) u64);

impl Draws {
    pub(crate) fn under(&mut self, count: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut drawn = self.0;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        u32::try_from((drawn ^ (drawn >> 31)) % u64::from(count)).expect("under a `u32`")
    }

    /// A number of 28 digits at most, the last of them often zeros.
    pub(crate) fn number(&mut self) -> Decimal {
        let digits = self.under(29);
        let mut mantissa = (0..digits).fold(0, |held, _| held * 10 + i128::from(self.under(10)));
        let zeros = 10_i128.pow(self.under(4));
        mantissa -= mantissa % zeros;
        let sign = [1, -1][self.under(2) as usize];
        Decimal::new(sign * mantissa, self.under(29)).expect("28 digits at most")
    }

    fn text(&mut self) -> String {
        const LETTERS: [&str; 6] = ["a", "é", " ", "\t", "👩‍👧", "e\u{301}"];
        let letters = (0..self.under(12)).map(|_| LETTERS[self.under(6) as usize]);
        letters.collect()
    }
}

#[tokio::test]
async fn what_fits_is_what_the_server_keeps_as_it_is() {
    let mut draws = Draws(1);
    let mut asked = Vec::new();
    let mut fit = 0;
    for _ in 0..4_000 {
        let precision = 1 + draws.under(30);
        let scale = draws.under(precision + 1);
        let held = draws.number();
        let digits = ColumnSize::Digits {
            precision,
            scale: scale.cast_signed(),
        };
        let text = draws.text();
        let length = ColumnSize::Length(1 + draws.under(12));
        for (size, value, written, base) in [
            (digits, Value::Numeric(held), held.to_string(), "numeric"),
            (length, Value::Text(text.clone()), text, "text"),
        ] {
            let takes = size.takes(&value);
            fit += usize::from(takes);
            let written = text_in_sql(&written);
            asked.push(format!("({written}, '{base}', '{size}', {takes})"));
        }
    }
    assert!((2_000..6_000).contains(&fit), "both are drawn: {fit}");
    let database = holding(KEEPS).await;
    let told = format!(
        "SELECT concat_ws(' ', quote_literal(held), 'in', of, takes) AS told \
         FROM (VALUES {}) AS drawn (held, base, of, takes) WHERE keeps(held, base, of) <> takes",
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
