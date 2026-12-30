//! A column: what a statement says of it, and each change of one that stands.

use nest_rs_database::__private::{EntityInfo, SqlType, text_in_sql};

use super::cast::Cast;
use super::foreign_keys::{inline, may_point};
use super::names::{Name, Names, Suffix, derived, free};
use super::notes::{commented, fails, note, reads, rewrites, stops};
use super::object::Object;
use super::piece::{Piece, Place, Undone};
use super::rehearsal::Reading;
use super::renames::follow;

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

/// The line giving the rows of `table` that stand the column of `entity` at `place`, which the
/// developer writes.
pub(super) fn fill(reading: &Reading, table: &Name, entity: &EntityInfo, place: usize) -> Piece {
    let names = reading.names();
    let column = name(entity, place);
    let (of, written) = (names.relation(table), names.one(&column));
    let mut line = format!("to write: the {column} of each row of {of} that stands");
    if !entity.columns[place].name.is_of_a_group() {
        line.push_str(
            ". If one value is right for every row: write #[column(default = …)], delete these \
             files and their lines in the list, then draft again",
        );
    }
    let update = commented(&format!(
        "UPDATE {of} SET {written} = … WHERE {written} IS NULL;"
    ));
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
/// which the last reads while the app goes on. `added` says that this draft made it.
pub(super) fn require(reading: &Reading, table: &Name, column: &str, added: bool) -> Vec<Piece> {
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(column));
    let validate = |constraint: &str| {
        let name = format!("validate_{}_{column}", table.name);
        Piece::validate(name, &of, constraint, none(column))
    };
    let held = reading.standing.column(table, column);
    if let Some(unchecked) = held.and_then(|held| held.unchecked.as_ref()) {
        return vec![validate(&names.one(unchecked))];
    }
    let derived = derived(&table.name, &[column.to_owned()], Suffix::NotNull);
    let constraint = free(&derived, |name| reading.constrains(table, name));
    let constraint = names.one(&constraint);
    let mut up = vec![note(&format!(
        "from the moment this is applied, a release still running that says nothing of {column} is \
         refused its inserts, and its updates of a row whose {column} is null"
    ))];
    up.extend(added.then(|| {
        note(
            "to have none refused, take two releases: in the first the field is an Option, which \
             it writes, and the rows that stand are filled; in the second it is required",
        )
    }));
    up.push(format!(
        "ALTER TABLE {of} ADD CONSTRAINT {constraint} NOT NULL {written} NOT VALID;"
    ));
    let first = Piece::shared(
        format!("require_{}_{column}", table.name),
        up,
        vec![format!(
            "ALTER TABLE {of} ALTER COLUMN {written} DROP NOT NULL;"
        )],
    );
    vec![first, validate(&constraint)]
}

fn none(column: &str) -> String {
    fails(&format!("a row still has a null {column}"))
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
        none(column),
        format!("ALTER TABLE {of} ALTER COLUMN {written} SET NOT NULL;"),
    ];
    Piece::shared(format!("change_{}_{column}", table.name), up, down)
}

/// `column` without its default, which an insert writes a null over; none where that is its
/// domain's.
pub(super) fn drop_default(reading: &Reading, table: &Name, column: &str) -> Option<Piece> {
    let names = reading.names();
    let held = reading.standing.column(table, column)?;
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

/// The statement making `constant` the default of `column`.
pub(super) fn set_default(reading: &Reading, table: &Name, column: &str, constant: &str) -> Piece {
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(column));
    let alter = |way: &str| format!("ALTER TABLE {of} ALTER COLUMN {written} {way};");
    let held = reading.standing.column(table, column);
    let held = held.and_then(|held| held.default.as_deref());
    let back = held.map_or("DROP DEFAULT".into(), |held| {
        format!("SET DEFAULT {}", literal(held))
    });
    Piece::shared(
        format!("change_{}_{column}", table.name),
        vec![alter(&format!("SET DEFAULT {constant}"))],
        vec![alter(&back)],
    )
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

/// Whether the database computes the column of `entity` at `place` from others.
pub(super) fn is_computed(entity: &EntityInfo, place: usize) -> bool {
    matches!(filling(entity, place), Filling::Computed)
}

/// Whether each insert gives the column of `entity` at `place`: nothing else fills it.
pub(super) fn is_given(entity: &EntityInfo, place: usize) -> bool {
    matches!(filling(entity, place), Filling::Nothing)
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
    let mut up = stops(reading, old, old);
    up.push(renamed(old, new));
    up.append(&mut followed.up);
    followed.down.push(renamed(new, old));
    let name = format!("rename_{}_{old}", table.name);
    (Piece::shared(name, up, followed.down), followed.renamed)
}

/// `column` of `table`, gone with its values.
pub(super) fn drop(reading: &Reading, table: &Name, column: &str) -> Piece {
    let names = reading.names();
    let mut up = leaves(reading, table, column);
    up.extend(stops(reading, column, column));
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
    let held = reading.standing.column(table, column);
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

fn fits() -> String {
    fails("a value does not fit")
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
    let standing = reading.standing.column(table, &column);
    let from = standing.map_or(held, |column| &column.sql);
    let default = standing.and_then(|column| column.default.as_deref());
    let sequence = standing.and_then(|column| column.sequence.as_ref());
    let does = Cast::between(held, &said);
    let using = Cast::using(&written, held, &said, &to);
    // Postgres casts a default as it does a value, by itself or not at all.
    let by_itself = using.is_empty() && !matches!(does, Cast::Loses(_));
    let renewed = default.filter(|_| !by_itself || Cast::renews_a_default(held, &said));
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
    let set = renewed.and_then(|default| match (&own, does) {
        (Some(own), _) => Some(own.as_str()),
        (None, Cast::Loses(_)) => None,
        _ => Some(literal(default)),
    });
    let whole =
        sequence.filter(|_| matches!(sql, SqlType::SmallInt | SqlType::Int | SqlType::BigInt));
    let counted = |to: &str| whole.map(|(name, _)| format!("ALTER SEQUENCE {name} AS {to};"));
    let mut up = Vec::new();
    let mut rehearsed = None;
    let words = match does {
        Cast::Loses(why) => {
            let how = Cast::to_correct(&written, held, sql, &to);
            let lost = renewed.filter(|_| own.is_none()).map(literal);
            let lost = lost.map(|default| format!(". Its default was {default}: say it again"));
            up.push(note(&format!(
                "to write: how each {from} becomes {to}. By itself, {why}{}",
                lost.unwrap_or_default()
            )));
            let nulls = format!(" USING NULL::{to}");
            rehearsed = Some(vec![changed(&to, &nulls, set)]);
            up.push(commented(&changed(&to, &how, set)));
            format!("to write: by itself, {why}")
        }
        _ => {
            up.extend(Cast::rewrites(held, &to).then(|| rewrites(&of)));
            up.push(note(&format!(
                "a release still running that reads {}.{column} as {from} fails from the moment \
                 this is applied",
                names.said(table)
            )));
            if does == Cast::Fails {
                up.push(fits());
            }
            up.push(changed(&to, &using, set));
            up.extend(counted(&to));
            match does {
                Cast::Fails => format!("made {to}, where every value fits"),
                Cast::Loosens(why) => format!("made {to}: {why}"),
                _ => format!("made {to}"),
            }
        }
    };
    // One of no length takes any text.
    let bounded = from != "character varying";
    let back = Cast::between(&said, if bounded { held } else { "text" });
    let undone = match back {
        Cast::Loses(why) => Undone::Never(format!("from {to} to {from}, {why}")),
        _ => {
            let using = Cast::using(&written, &said, held, from);
            let rewrites = Cast::rewrites(&said, from).then(|| rewrites(&of));
            let mut down: Vec<_> = rewrites.into_iter().collect();
            // A length or a precision, which no entity says.
            if back == Cast::Fails || standing.is_some_and(|held| held.length().is_some()) {
                down.push(fits());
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
