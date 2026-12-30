//! What a command will do, decided whole before anything is touched.

use std::collections::HashMap;

use super::migration::{Down, Migration};
use super::record::Record;

/// A migration, and whether it was cut before its end.
pub(crate) type Step = (&'static Migration, bool);

/// What the database says was applied.
pub(crate) struct Held<'a> {
    pub(crate) ours: &'a [Record],
    /// Each name SeaORM's own record lists.
    pub(crate) seaorm: &'a [String],
}

#[derive(Debug)]
pub(crate) struct Up {
    pub(crate) to_apply: Vec<Step>,
    /// Those of them recorded alone: the database holds all they stand for.
    pub(crate) alone: Vec<&'static str>,
    /// Applied by another release, in no file of this binary.
    pub(crate) unknown: Vec<String>,
    /// Never applied, and older than one already applied.
    pub(crate) late: Vec<&'static str>,
}

/// What is pending or interrupted in `list`, up to `to`.
pub(crate) fn up(
    list: &'static [Migration],
    held: &Held<'_>,
    to: Option<&str>,
) -> Result<Up, String> {
    let end = match to {
        None => list.len(),
        Some(to) => list
            .iter()
            .position(|migration| migration.name == to)
            .map(|at| at + 1)
            .ok_or("no migration of that name is in this binary")?,
    };
    let known = by_name(list);
    as_recorded(&known, held.ours)?;
    let records = held.ours.iter();
    let records: Vec<&Record> = records
        .filter(|record| !is_replaced(list, &record.name))
        .collect();
    let interrupted: HashMap<&str, bool> = records
        .iter()
        .map(|record| (record.name.as_str(), record.interrupted))
        .collect();
    let last = interrupted.keys().max().copied().unwrap_or_default();
    let mut to_apply = Vec::new();
    let mut alone = Vec::new();
    let mut late = Vec::new();
    for migration in &list[..end] {
        let recorded = interrupted.get(migration.name);
        if recorded.is_none() {
            if stands_for_what_is_held(list, migration, held)? {
                alone.push(migration.name);
            }
            if migration.name < last {
                late.push(migration.name);
            }
        }
        if recorded != Some(&false) {
            to_apply.push((migration, recorded.is_some()));
        }
    }
    let unknown = records
        .iter()
        .filter(|record| !known.contains_key(record.name.as_str()))
        .map(|record| record.name.clone())
        .collect();
    Ok(Up {
        to_apply,
        alone,
        unknown,
        late,
    })
}

/// Whether one of `list` stands for `name`.
pub(crate) fn is_replaced(list: &[Migration], name: &str) -> bool {
    list.iter().any(|one| one.replaces.contains(&name))
}

/// Whether the database holds all that `migration`, never recorded, stands for. One that holds a
/// part of it, or none of it and what no file here knows, stopped inside it.
pub(crate) fn stands_for_what_is_held(
    list: &[Migration],
    migration: &Migration,
    held: &Held<'_>,
) -> Result<bool, String> {
    if migration.replaces.is_empty() {
        return Ok(false);
    }
    let stopped = |last: &str| {
        Err(format!(
            "this database stopped at {last}, inside what {} replaces: deploy the release before \
             it first",
            migration.name
        ))
    };
    let mut last = None;
    let mut missing = false;
    for name in migration.replaces {
        match held.ours.iter().find(|record| record.name == *name) {
            Some(record) if record.interrupted => return stopped(name),
            None if !held.seaorm.iter().any(|one| one == name) => missing = true,
            _ => last = Some(*name),
        }
    }
    let known = |name: &str| list.iter().any(|one| one.name == name) || is_replaced(list, name);
    let ours = held.ours.iter().map(|record| &record.name);
    let stranger = || held.seaorm.iter().chain(ours).rfind(|name| !known(name));
    match last {
        Some(last) if missing => stopped(last),
        Some(_) => Ok(true),
        None => stranger().map_or(Ok(false), |last| stopped(last)),
    }
}

/// The last `steps` applied, newest first.
pub(crate) fn down(
    list: &'static [Migration],
    records: &[Record],
    steps: usize,
) -> Result<Vec<Step>, String> {
    let Some(kept) = records.len().checked_sub(steps) else {
        return Err(format!(
            "down {steps} asked, and {} are applied",
            records.len()
        ));
    };
    let known = by_name(list);
    let chosen = &records[kept..];
    as_recorded(&known, chosen)?;
    chosen
        .iter()
        .rev()
        .map(|record| {
            let name = &record.name;
            let migration = *known.get(name.as_str()).ok_or_else(|| {
                format!(
                    "{name} was applied by another release, which alone holds what undoes it: \
                     run that release's migrate"
                )
            })?;
            match migration.down {
                Down::Sql(_) => Ok((migration, record.interrupted)),
                Down::Never { why } => Err(format!("{name} cannot be undone: {why}")),
            }
        })
        .collect()
}

pub(crate) fn by_name(list: &'static [Migration]) -> HashMap<&'static str, &'static Migration> {
    list.iter()
        .map(|migration| (migration.name, migration))
        .collect()
}

/// What was applied is what the files still say. What was interrupted, which only a file
/// outside a transaction can be, is taken again there, whatever else its file says now.
fn as_recorded(
    known: &HashMap<&'static str, &'static Migration>,
    records: &[Record],
) -> Result<(), String> {
    for record in records {
        let Some(migration) = known.get(record.name.as_str()) else {
            continue;
        };
        let Record { name, at, .. } = record;
        if record.interrupted && !migration.outside {
            return Err(format!(
                "{name} was interrupted outside a transaction and its file now runs inside \
                 one: put `-- outside a transaction` back as its first line and run it again, \
                 or remove by hand what it left, then DELETE FROM nestrs_migrations WHERE \
                 name = '{name}'"
            ));
        }
        if !record.interrupted && migration.checksum() != record.checksum {
            return Err(format!(
                "{name} changed since it was applied on {at}: put the file back, and write \
                 what changes in a new migration. On a database whose rows you can lose, \
                 `migrate fresh` starts again"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::migration::Part;
    use super::*;

    /// [`super::up`] on a database SeaORM never migrated.
    fn up(list: &'static [Migration], ours: &[Record], to: Option<&str>) -> Result<Up, String> {
        super::up(list, &Held { ours, seaorm: &[] }, to)
    }

    const fn part(sql: &'static str) -> Part {
        Part {
            sql,
            line: 1,
            statements: &[(0, 1)],
        }
    }

    const fn one(name: &'static str, down: Down) -> Migration {
        Migration {
            name,
            outside: false,
            replaces: &[],
            up: part(name),
            down,
        }
    }

    const LIST: &[Migration] = &[
        one("a", Down::Sql(part("undo"))),
        one(
            "b",
            Down::Never {
                why: "its rows are gone",
            },
        ),
        Migration {
            outside: true,
            ..one("c", Down::Sql(part("undo")))
        },
    ];

    /// The records of `names`, applied in that order.
    fn applied(names: &[&'static str]) -> Vec<Record> {
        names
            .iter()
            .map(|name| Record {
                name: (*name).to_owned(),
                checksum: one(name, Down::Sql(part("undo"))).checksum(),
                interrupted: false,
                environment: "development".to_owned(),
                at: "2026-12-24 09:14 UTC".to_owned(),
            })
            .collect()
    }

    fn names(steps: &[Step]) -> Vec<&'static str> {
        steps.iter().map(|(one, _)| one.name).collect()
    }

    #[test]
    fn up_applies_what_is_pending_in_the_order_of_the_list() {
        let plan = up(LIST, &applied(&["z", "b"]), None).expect("a plan");
        assert_eq!(names(&plan.to_apply), ["a", "c"]);
        assert_eq!(
            (plan.unknown, plan.late),
            (vec!["z".to_owned()], vec!["a", "c"])
        );
        let plan = up(LIST, &[], Some("b")).expect("a plan");
        assert_eq!(names(&plan.to_apply), ["a", "b"]);
        assert!(plan.late.is_empty() && plan.unknown.is_empty());
        assert_eq!(
            up(LIST, &[], Some("s3cr3t")).expect_err("no such name"),
            "no migration of that name is in this binary"
        );
    }

    #[test]
    fn what_stands_for_others_is_told_apart_by_all_that_the_database_holds() {
        const NEVER: Down = Down::Never { why: "it stands" };
        const LIST: &[Migration] = &[
            one("a", NEVER),
            Migration {
                replaces: &["b", "c"],
                ..one("bc", NEVER)
            },
            Migration {
                replaces: &["d", "e"],
                ..one("de", NEVER)
            },
        ];
        let stopped = |last: &str, name: &str| {
            Err(format!(
                "this database stopped at {last}, inside what {name} replaces: deploy the release \
                 before it first"
            ))
        };
        for (ours, seaorm, planned) in [
            (&[][..], &[][..], Ok(vec![])),
            (&["a"], &[], Ok(vec![])),
            (&["a", "b", "c"], &[], Ok(vec!["bc"])),
            (&["a", "c"], &["b"], Ok(vec!["bc"])),
            (&["a"], &["b", "c", "d", "e"], Ok(vec!["bc", "de"])),
            (&["a", "b", "c", "z"], &[], stopped("z", "de")),
            (&["a", "c"], &[], stopped("c", "bc")),
            (&["a"], &["d"], stopped("d", "de")),
            (&["a", "y", "z"], &["x"], stopped("z", "bc")),
            (&[], &["x", "y"], stopped("y", "bc")),
        ] {
            let held = Held {
                ours: &applied(ours),
                seaorm: &seaorm.iter().map(ToString::to_string).collect::<Vec<_>>(),
            };
            let plan = super::up(LIST, &held, None);
            assert_eq!(plan.map(|plan| plan.alone), planned, "{ours:?} {seaorm:?}");
        }
    }

    #[test]
    fn down_undoes_the_last_applied_first() {
        let plan = down(LIST, &applied(&["c", "a"]), 2).expect("a plan");
        assert_eq!(names(&plan), ["a", "c"]);
        for (records, steps, why) in [
            (vec!["a"], 2, "down 2 asked, and 1 are applied"),
            (vec!["b", "c"], 2, "b cannot be undone: its rows are gone"),
            (
                vec!["z"],
                1,
                "z was applied by another release, which alone holds what undoes it: run that release's migrate",
            ),
        ] {
            assert_eq!(down(LIST, &applied(&records), steps).expect_err(why), why);
        }
    }

    #[test]
    fn a_file_changed_since_it_was_applied_stops_both() {
        const WHY: &str = "a changed since it was applied on 2026-12-24 09:14 UTC: put the file back, and write what changes in a new migration. On a database whose rows you can lose, `migrate fresh` starts again";
        let mut records = applied(&["a", "c"]);
        records[0].checksum = "another".to_owned();
        assert_eq!(up(LIST, &records, None).expect_err("changed"), WHY);
        assert_eq!(down(LIST, &records, 2).expect_err("changed"), WHY);
        let plan = down(LIST, &records, 1).expect("it is not among the last one");
        assert_eq!(names(&plan), ["c"]);
    }

    #[test]
    fn one_cut_before_its_end_is_taken_again_whatever_its_file_says_now() {
        let mut records = applied(&["c", "a"]);
        records[0].interrupted = true;
        records[0].checksum = "another".to_owned();
        let plan = up(LIST, &records, None).expect("a plan");
        assert_eq!(names(&plan.to_apply), ["b", "c"]);
        assert_eq!(
            plan.to_apply.iter().map(|step| step.1).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(plan.late, ["b"]);
        let plan = down(LIST, &records, 2).expect("a plan");
        assert_eq!(
            plan.iter().map(|step| step.1).collect::<Vec<_>>(),
            [false, true]
        );
    }
}
