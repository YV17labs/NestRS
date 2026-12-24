//! What a command will do, decided whole before anything is touched.

use std::collections::HashMap;

use super::migration::{Down, Migration};
use super::record::Record;

/// A migration, and whether it was cut before its end.
pub(crate) type Step = (&'static Migration, bool);

#[derive(Debug)]
pub(crate) struct Up {
    pub(crate) to_apply: Vec<Step>,
    /// Applied by another release, in no file of this binary.
    pub(crate) unknown: Vec<String>,
    /// Never applied, and older than one already applied.
    pub(crate) late: Vec<&'static str>,
}

/// What is pending or interrupted in `list`, up to `to`.
pub(crate) fn up(
    list: &'static [Migration],
    records: &[Record],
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
    as_recorded(&known, records)?;
    let interrupted: HashMap<&str, bool> = records
        .iter()
        .map(|record| (record.name.as_str(), record.interrupted))
        .collect();
    let last = interrupted.keys().max().copied().unwrap_or_default();
    let mut to_apply = Vec::new();
    let mut late = Vec::new();
    for migration in &list[..end] {
        let recorded = interrupted.get(migration.name);
        if recorded.is_none() && migration.name < last {
            late.push(migration.name);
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
        unknown,
        late,
    })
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
