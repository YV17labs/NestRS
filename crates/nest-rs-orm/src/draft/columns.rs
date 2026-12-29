//! A column: what a statement says of it, and each change of one that stands.

use nest_rs_database::__private::{EntityInfo, SqlType, text_in_sql};

use super::cast::Cast;
use super::foreign_keys::{inline, may_point};
use super::names::{Name, Names, Suffix, derived, free};
use super::object::Object;
use super::piece::{Piece, Place, Undone, commented, note};
use super::rehearsal::Reading;
use super::tables::{follow, stops};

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

/// The column of `entity` at `place`, added to `table`, which stood, and what its line says.
pub(super) fn add(
    reading: &Reading,
    table: &Name,
    entity: &EntityInfo,
    place: usize,
) -> (Piece, String) {
    let column = &entity.columns[place];
    let (of, column_name) = (reading.names().relation(table), name(entity, place));
    let (filling, sql) = (filling(entity, place), written_type(reading, column.sql));
    let bare = matches!(filling, Filling::Nothing);
    let later = bare && !column.nullable;
    let mut defined = definition(reading, entity, place, !column.nullable && !later);
    let mut relations = entity.relations.iter();
    // Postgres reads each row for a key added with a default.
    if let Some(by) = relations.find(|by| by.key == place)
        && bare
        && may_point(reading, by)
    {
        defined.sql.push_str(&inline(reading, table, entity, by));
    }
    let added = |defined: &str| format!("ALTER TABLE {of} ADD COLUMN {defined};");
    let rewrites = rewrites(&of);
    let (mut up, rehearsed) = match &defined.to_write {
        None => (vec![added(&defined.sql)], None),
        Some((line, stand_in)) => (
            vec![format!("{} {}", added(&defined.sql), note(line))],
            Some(vec![added(stand_in)]),
        ),
    };
    let field = format!("{}.{column_name}", entity.name);
    let words = match &filling {
        Filling::Nothing if later => {
            format!("; to write: the {column_name} of each row that stands")
        }
        Filling::Nothing => ", may be null".into(),
        Filling::Default(default) => format!(", {default} for the rows that stand"),
        Filling::Identity(_) => ", an identity".into(),
        Filling::Given => format!("; to write: the default of {field}"),
        Filling::Computed => format!("; to write: what {field} is computed from"),
    };
    let quick = matches!(filling, Filling::Nothing | Filling::Default(_));
    if !quick {
        up.insert(0, rewrites);
    }
    let gone = format!(
        "ALTER TABLE {of} DROP COLUMN {};",
        reading.names().one(&column_name)
    );
    let piece = Piece {
        place: if quick { Place::Shared } else { Place::Alone },
        rehearsed,
        ..Piece::shared(format!("add_{}_{column_name}", table.name), up, vec![gone])
    };
    (piece, format!("added as {sql}{words}"))
}

fn rewrites(of: &str) -> String {
    note(&format!(
        "rewrites every row of {of}, which no one reads nor writes meanwhile"
    ))
}

/// That a statement holds `of` for as long as it reads it.
pub(super) fn reads(of: &str) -> String {
    note(&format!(
        "reads every row of {of}, which no one reads nor writes meanwhile"
    ))
}

/// That a statement keeps `of` from being written for as long as it reads it.
pub(super) fn reads_unwritten(of: &str) -> String {
    note(&format!(
        "reads every row of {of}, which no one writes meanwhile"
    ))
}

const HOLDS_NONE: &str = "-- fails, and changes nothing, while a row holds none";

/// The line giving the rows of `table` that stand the column of `entity` at `place`, which the
/// developer writes.
pub(super) fn fill(reading: &Reading, table: &Name, entity: &EntityInfo, place: usize) -> Piece {
    let names = reading.names();
    let column = name(entity, place);
    let (of, written) = (names.relation(table), names.one(&column));
    let mut line = format!("to write: the {column} of each row of {of} that stands");
    if !entity.columns[place].name.is_of_a_group() {
        line.push_str(
            "; where one value is right for every row, #[column(default = …)] does it in one file",
        );
    }
    let update = format!("-- UPDATE {of} SET {written} = … WHERE {written} IS NULL;");
    Piece {
        rehearsed: Some(Vec::new()),
        ..Piece::alone(
            format!("fill_{}_{column}", table.name),
            vec![note(&line), update],
            Undone::By(vec![
                "-- nothing: the column leaves with the file that added it".into(),
            ]),
        )
    }
}

/// `column` never null: held to each row written from the first on, then to those that stand,
/// which the second reads while the app goes on.
pub(super) fn require(reading: &Reading, table: &Name, column: &str) -> [Piece; 2] {
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(column));
    let derived = derived(&table.name, &[column.to_owned()], Suffix::NotNull);
    let constraint = free(&derived, |name| reading.constrains(table, name));
    let constraint = names.one(&constraint);
    let first = Piece::shared(
        format!("require_{}_{column}", table.name),
        vec![
            "-- a release still running that does not fill it is refused its inserts from the \
             moment this is applied"
                .into(),
            format!("ALTER TABLE {of} ADD CONSTRAINT {constraint} NOT NULL {written} NOT VALID;"),
        ],
        vec![format!(
            "ALTER TABLE {of} ALTER COLUMN {written} DROP NOT NULL;"
        )],
    );
    let name = format!("validate_{}_{column}", table.name);
    [first, validate(name, &of, &constraint, HOLDS_NONE)]
}

/// The rows of `of` that stand held to `constraint`, which each written since is already.
pub(super) fn validate(name: String, of: &str, constraint: &str, fails: &str) -> Piece {
    Piece::alone(
        name,
        vec![
            note(&format!(
                "reads every row of {of}, which is read and written meanwhile"
            )),
            fails.into(),
            format!("ALTER TABLE {of} VALIDATE CONSTRAINT {constraint};"),
        ],
        Undone::By(vec![
            "-- nothing: the constraint leaves with the file that added it".into(),
        ]),
    )
}

/// `column` null from now on, where a row holds none.
pub(super) fn loosen(reading: &Reading, table: &Name, column: &str, read: bool) -> Piece {
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(column));
    let note = "-- a release still running whose field is no Option refuses to start on it";
    let mut up = vec![format!(
        "ALTER TABLE {of} ALTER COLUMN {written} DROP NOT NULL;"
    )];
    if read {
        up.insert(0, note.into());
    }
    let down = vec![
        reads(&of),
        HOLDS_NONE.into(),
        format!("ALTER TABLE {of} ALTER COLUMN {written} SET NOT NULL;"),
    ];
    Piece::shared(format!("change_{}_{column}", table.name), up, down)
}

/// `column` without its default, which an insert writes a null over; none where that is its
/// domain's.
pub(super) fn drop_default(reading: &Reading, table: &Name, column: &str) -> Option<Piece> {
    let names = reading.names();
    let held = reading.standing.table(table)?.column(column)?;
    let default = held.default.as_deref().map(literal)?;
    let alter = format!(
        "ALTER TABLE {} ALTER COLUMN {}",
        names.relation(table),
        names.one(column)
    );
    let left = format!(
        "a release still running that leaves {column} to the table writes a null from the moment \
         this is applied"
    );
    Some(Piece::shared(
        format!("change_{}_{column}", table.name),
        vec![note(&left), format!("{alter} DROP DEFAULT;")],
        vec![format!("{alter} SET DEFAULT {default};")],
    ))
}

/// The database's own number for each row of `table`, past the greatest that stands.
pub(super) fn count(reading: &Reading, table: &Name, entity: &EntityInfo, place: usize) -> Piece {
    let names = reading.names();
    let (of, column) = (names.relation(table), name(entity, place));
    let (written, way) = (
        names.one(&column),
        match filling(entity, place) {
            Filling::Identity(way) => way,
            _ => "BY DEFAULT",
        },
    );
    let past = format!(
        "SELECT setval(pg_get_serial_sequence({}, {}), coalesce(max({written}), 0) + 1, false) \
         FROM {of};",
        text_in_sql(&of),
        text_in_sql(&column)
    );
    let alter = format!("ALTER TABLE {of} ALTER COLUMN {written}");
    Piece::shared(
        format!("change_{}_{column}", table.name),
        vec![format!("{alter} ADD GENERATED {way} AS IDENTITY;"), past],
        vec![format!("{alter} DROP IDENTITY;")],
    )
}

/// Whether the column of `entity` at `place` is numbered by the database, and what its line says
/// of what fills it otherwise.
pub(super) fn unfilled(entity: &EntityInfo, place: usize) -> Option<String> {
    let field = format!("{}.{}", entity.name, name(entity, place));
    match filling(entity, place) {
        Filling::Identity(_) => None,
        Filling::Computed => Some(format!("what {field} is computed from")),
        _ => Some(format!("the default of {field}")),
    }
}

/// What fills the column of `entity` at `place`, a plain one that stood, as the developer is to
/// write it.
pub(super) fn give(reading: &Reading, table: &Name, entity: &EntityInfo, place: usize) -> Piece {
    let names = reading.names();
    let (of, column) = (names.relation(table), name(entity, place));
    let written = names.one(&column);
    let file = format!("change_{}_{column}", table.name);
    let what = unfilled(entity, place).unwrap_or_default();
    let line = note(&format!("to write: {what}, in place of the …"));
    if entity.columns[place].generated {
        let defined = definition(reading, entity, place, !entity.columns[place].nullable);
        let made = |defined: &str| {
            format!("ALTER TABLE {of} DROP COLUMN {written}, ADD COLUMN {defined};")
        };
        let stand_in = defined.to_write.map_or(String::new(), |(_, sql)| sql);
        let mut up = leaves(reading, table, &column);
        up.push(rewrites(&of));
        up.push(line);
        up.push(made(&defined.sql));
        return Piece {
            rehearsed: Some(vec![made(&stand_in)]),
            ..Piece::alone(
                file,
                up,
                Undone::Never(format!("the values of {}.{column} are gone", table.name)),
            )
        };
    }
    let sql = written_type(reading, entity.columns[place].sql);
    let alter = format!("ALTER TABLE {of} ALTER COLUMN {written}");
    Piece {
        rehearsed: Some(vec![format!("{alter} SET DEFAULT coalesce(NULL::{sql});")]),
        ..Piece::alone(
            file,
            vec![line, format!("{alter} SET DEFAULT …;")],
            Undone::By(vec![format!("{alter} DROP DEFAULT;")]),
        )
    }
}

/// `old`, a column of `table`, called `new` from now on, and so is what was named after it.
pub(super) fn rename(
    reading: &Reading,
    table: &Name,
    old: &str,
    new: &str,
) -> (Piece, Vec<(Object, Object)>) {
    let names = reading.names();
    let of = names.relation(table);
    let renamed = |from: &str, to: &str| {
        let (from, to) = (names.one(from), names.one(to));
        format!("ALTER TABLE {of} RENAME COLUMN {from} TO {to};")
    };
    let now = |column: &str| if column == old { new } else { column }.to_owned();
    let mut followed = follow(reading, table, table, now);
    let mut up = vec![stops(old), renamed(old, new)];
    up.append(&mut followed.up);
    followed.down.push(renamed(new, old));
    let name = format!("rename_{}_{old}", table.name);
    (Piece::shared(name, up, followed.down), followed.renamed)
}

/// `column` of `table`, gone with its values.
pub(super) fn drop(reading: &Reading, table: &Name, column: &str) -> Piece {
    let names = reading.names();
    let mut up = leaves(reading, table, column);
    up.push(stops(column));
    up.push(format!(
        "ALTER TABLE {} DROP COLUMN {};",
        names.relation(table),
        names.one(column)
    ));
    let gone = format!("the values of {}.{column} are gone", names.said(table));
    let name = format!("drop_{}_{column}", table.name);
    Piece::alone(name, up, Undone::Never(gone))
}

/// The line naming what Postgres drops with `column`, where it does.
fn leaves(reading: &Reading, table: &Name, column: &str) -> Vec<String> {
    let table = reading.standing.table(table);
    let held = table.and_then(|table| table.column(column));
    let leaves = held.map_or(&[][..], |held| &held.leaves_with);
    let line = (!leaves.is_empty()).then(|| format!("leaves with it: {}", leaves.join(", ")));
    line.iter().map(|line| note(line)).collect()
}

/// The one statement that changes the table `of` in each of these ways.
pub(super) fn altered(of: &str, ways: &[String]) -> String {
    match ways {
        [one] => format!("ALTER TABLE {of} {one};"),
        _ => format!("ALTER TABLE {of}\n    {};", ways.join(",\n    ")),
    }
}

/// `default` as a person writes it: a literal, without the type Postgres casts it to.
pub(super) fn literal(default: &str) -> &str {
    let quoted = default.starts_with('\'') || default.starts_with("E'");
    match default.rfind('\'') {
        Some(end) if quoted => {
            let cast = &default[end + 1..];
            let whole = cast.is_empty() || cast.starts_with("::");
            if whole { &default[..=end] } else { default }
        }
        _ => default,
    }
}

/// The column of `entity` at `place`, of the type `held` says, made the one its field reads; and
/// what its line says.
pub(super) fn retype(
    reading: &Reading,
    table: &Name,
    entity: &EntityInfo,
    place: usize,
    held: &str,
) -> (Piece, String) {
    let names = reading.names();
    let (of, column) = (names.relation(table), name(entity, place));
    let written = names.one(&column);
    let (sql, said) = (
        entity.columns[place].sql,
        entity.columns[place].sql.to_string(),
    );
    let to = written_type(reading, sql);
    let standing = reading.standing.table(table);
    let standing = standing.and_then(|table| table.column(&column));
    let from = standing.map_or(held, |column| &column.sql);
    let default = standing.and_then(|column| column.default.as_deref());
    let renewed = default.filter(|_| Cast::renews_a_default(held, &said));
    let sequence = standing.and_then(|column| column.sequence.as_ref());
    let changed = |to: &str, using: &str, default: Option<&str>| {
        let mut clauses = vec![format!("ALTER COLUMN {written} TYPE {to}{using}")];
        if renewed.is_some() {
            clauses.insert(0, format!("ALTER COLUMN {written} DROP DEFAULT"));
        }
        if let Some(default) = default {
            clauses.push(format!("ALTER COLUMN {written} SET DEFAULT {default}"));
        }
        altered(&of, &clauses)
    };
    let own = entity.constant(place);
    let set = renewed.map(|default| own.as_deref().unwrap_or_else(|| literal(default)));
    let does = Cast::between(held, &said);
    let using = Cast::using(&written, held, &said, &to);
    let whole =
        sequence.filter(|_| matches!(sql, SqlType::SmallInt | SqlType::Int | SqlType::BigInt));
    let counted = |to: &str| whole.map(|(name, _)| format!("ALTER SEQUENCE {name} AS {to};"));
    let mut up = Vec::new();
    let mut rehearsed = None;
    let words = match does {
        Cast::Loses(why) => {
            let how = Cast::to_correct(&written, held, sql, &to);
            up.push(note(&format!(
                "to write: how each {from} becomes {to}. By itself, {why}"
            )));
            let nulls = format!(" USING NULL::{to}");
            rehearsed = Some(vec![changed(&to, &nulls, set)]);
            up.push(commented(&changed(&to, &how, set)));
            format!("to write: by itself, {why}")
        }
        _ => {
            up.push(rewrites(&of));
            up.push(note(&format!(
                "a release still running that reads {}.{column} as {from} fails from the moment \
                 this is applied",
                names.said(table)
            )));
            if does == Cast::Fails {
                up.push(FITS.into());
            }
            up.push(changed(&to, &using, set));
            up.extend(counted(&to));
            match does {
                Cast::Fails => format!("made {to}, where every value fits"),
                Cast::Loosens => {
                    format!("made {to}: what it found equal may differ from now on")
                }
                _ => format!("made {to}"),
            }
        }
    };
    let back = Cast::between(&said, held);
    let undone = match back {
        Cast::Loses(why) => Undone::Never(format!("from {to} to {from}, {why}")),
        _ => {
            let using = Cast::using(&written, &said, held, from);
            let mut down = vec![rewrites(&of)];
            if back == Cast::Fails {
                down.push(FITS.into());
            }
            if !matches!(does, Cast::Loses(_)) {
                down.extend(whole.map(|(name, was)| format!("ALTER SEQUENCE {name} AS {was};")));
            }
            down.push(changed(from, &using, renewed.map(literal)));
            Undone::By(down)
        }
    };
    let piece = Piece {
        rehearsed,
        ..Piece::alone(format!("change_{}_{column}", table.name), up, undone)
    };
    (piece, words)
}

const FITS: &str = "-- fails, and changes nothing, where a value does not fit";
