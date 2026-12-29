//! What a statement says of a column.

use nest_rs_database::__private::{EntityInfo, SqlType};

use super::names::Names;
use super::rehearsal::Reading;

/// What fills a column where a row is written without it.
enum Filling {
    Identity(&'static str),
    /// Computed, from what the developer is to write.
    Computed,
    /// By a default the developer is to write.
    Given,
    Default(String),
    Nothing,
}

fn filling(entity: &EntityInfo, place: usize) -> Filling {
    let column = &entity.columns[place];
    let integer = matches!(
        column.sql,
        SqlType::SmallInt | SqlType::Int | SqlType::BigInt
    );
    let counted = integer && entity.key == [place];
    if counted && column.generated {
        Filling::Identity("ALWAYS")
    } else if counted && column.filled && column.field == "id" {
        Filling::Identity("BY DEFAULT")
    } else if column.generated {
        Filling::Computed
    } else if [entity.created_at, entity.updated_at].contains(&Some(place)) {
        Filling::Default("now()".into())
    } else if let Some(constant) = entity.constant(place) {
        Filling::Default(constant)
    } else if column.filled {
        Filling::Given
    } else {
        Filling::Nothing
    }
}

/// The name of the column of `entity` at `place`.
pub(super) fn name(entity: &EntityInfo, place: usize) -> String {
    entity.columns[place].name.to_string()
}

/// The names of its columns at `places`.
pub(super) fn named(entity: &EntityInfo, places: &[usize]) -> Vec<String> {
    places.iter().map(|place| name(entity, *place)).collect()
}

/// `sql` as a statement writes it.
pub(super) fn written_type(reading: &Reading, sql: SqlType) -> String {
    match sql {
        SqlType::Enum(name, _) => {
            let of = reading.standing.type_of(name);
            reading.names().of_type(&of)
        }
        SqlType::Array(item) => format!("{}[]", written_type(reading, *item)),
        sql => sql.to_string(),
    }
}

/// What a column is said to be, in a `CREATE TABLE` or an `ADD COLUMN`.
pub(super) struct Definition {
    pub(super) sql: String,
    /// The line it leaves to the developer, and what stands in for it on the scratch database.
    pub(super) to_write: Option<(String, String)>,
}

/// The column of `entity` at `place`, never null where it is `required`.
pub(super) fn definition(
    reading: &Reading,
    entity: &EntityInfo,
    place: usize,
    required: bool,
) -> Definition {
    let column = &entity.columns[place];
    let sql = written_type(reading, column.sql);
    let column_name = name(entity, place);
    let head = format!("{} {sql}", Names(&reading.standing).one(&column_name));
    let null = if required { " NOT NULL" } else { "" };
    let said = format!("{}.{column_name}", entity.name);
    // Postgres keeps no default that is a plain null, and takes no column for one computed.
    let stand_in = format!("coalesce(NULL::{sql})");
    let whole = |sql| Definition {
        sql,
        to_write: None,
    };
    match filling(entity, place) {
        Filling::Identity(way) => whole(format!("{head}{null} GENERATED {way} AS IDENTITY")),
        Filling::Default(default) => whole(format!("{head}{null} DEFAULT {default}")),
        Filling::Nothing => whole(format!("{head}{null}")),
        Filling::Computed => {
            let computed = |from| format!("{head} GENERATED ALWAYS AS ({from}) STORED{null}");
            let line = format!("to write: what {said} is computed from, in place of the …");
            Definition {
                sql: computed("…"),
                to_write: Some((line, computed(&stand_in))),
            }
        }
        Filling::Given => {
            let line = format!("to write: the default of {said}, in place of the …");
            Definition {
                sql: format!("{head}{null} DEFAULT …"),
                to_write: Some((line, format!("{head}{null} DEFAULT {stand_in}"))),
            }
        }
    }
}
