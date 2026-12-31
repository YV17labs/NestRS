//! What a run would do, printed: `status`, and `up` and `down` with `--dry-run`. None of
//! it takes the lock or writes anything.

use nest_rs_core::__private::LineSafe;
use nest_rs_core::error_message;

use super::migration::{Migration, Part};
use super::plan::{self, Held};
use super::record::Record;
use super::run::Run;
use crate::ended::Ended;
use crate::process;

impl Run {
    pub(crate) async fn status(&mut self) -> Result<(), Ended> {
        let records = self.records().await?;
        let held = Held {
            ours: &records,
            seaorm: &self.seaorm(&records).await?,
        };
        let mut files = plan::by_name(self.list);
        let mut lines = Vec::new();
        let mut pending = 0;
        let told = |record: &&Record| plan::is_told(self.list, &records, &record.name);
        for record in records.iter().filter(told) {
            let file = files.remove(record.name.as_str());
            let state = match file {
                None => "unknown",
                Some(_) if record.interrupted => "interrupted",
                Some(file) if record.changed(file) => "changed",
                Some(_) => "applied",
            };
            let more = if state == "interrupted" {
                pending += 1;
                format!("began {}", record.at)
            } else {
                let by = record.replaced_by.as_ref();
                let by = by.map(|by| format!("replaced by {by}"));
                let stands = by.or_else(|| file.and_then(replaced));
                let stands = stands.map(|said| format!(", {said}")).unwrap_or_default();
                format!("{}, {}{stands}", record.at, record.environment)
            };
            lines.push((record.name.as_str(), state, more));
        }
        pending += files.len();
        lines.extend(files.into_iter().map(|(name, file)| {
            let outside = file.outside.then(|| "outside a transaction".to_owned());
            let unfinished = file
                .unfinished
                .then(|| "a line is left to write".to_owned());
            let more = match plan::stands_for_what_is_held(self.list, file, &held) {
                Ok(true) => replaced(file).map(|said| format!("{said}, recorded alone")),
                Ok(false) => unfinished.or_else(|| replaced(file)).or(outside),
                Err(why) => Some(why),
            };
            (name, "pending", more.unwrap_or_default())
        }));
        lines.sort_unstable();
        let wide = lines.iter().map(|(name, ..)| name.len()).max().unwrap_or(0);
        let dialer = self.session.dialer();
        let mut text = format!("{}, as {}\n", dialer.database(), dialer.user());
        for (name, state, more) in lines {
            let line = format!("  {state:<11} {name:<wide$}  {more}");
            text += &format!("{}\n", LineSafe(line.trim_end()));
        }
        print(&format!("{text}{pending} pending\n"))
    }

    pub(crate) async fn dry_up(&mut self, to: Option<&str>) -> Result<(), Ended> {
        let records = self.records().await?;
        let plan = self.plan_up(&records, to).await?;
        let mut text = String::new();
        for (migration, interrupted) in plan.to_apply {
            if plan.alone.contains(&migration.name) {
                text += &format!(
                    "-- {}: recorded alone, the database holds the {} it replaces\n\n",
                    migration.name,
                    migration.replaces.len()
                );
                continue;
            }
            if interrupted && let Some(part) = migration.undone_by() {
                text += &as_it_runs(migration, part);
            }
            text += &as_it_runs(migration, &migration.up);
        }
        print(&text)
    }

    pub(crate) async fn dry_down(&mut self, steps: usize) -> Result<(), Ended> {
        let records = plan::undoable(self.records().await?);
        let plan = plan::down(self.list, &records, steps).map_err(Ended::refused)?;
        let undone = plan
            .into_iter()
            .filter_map(|(migration, _)| Some(as_it_runs(migration, migration.undone_by()?)));
        print(&undone.collect::<String>())
    }
}

/// How many `migration` stands for, where it does.
fn replaced(migration: &'static Migration) -> Option<String> {
    let count = migration.replaces.len();
    (count > 0).then(|| format!("replaces {count}"))
}

/// All that `migration` runs at once: `part` as written, its last statement ended.
fn as_it_runs(migration: &Migration, part: &Part) -> String {
    let name = migration.name;
    let end = part.statements.last().map_or(0, |(_, end)| *end);
    let (sql, rest) = part.sql.split_at(end);
    let ended = rest.trim_start().starts_with(';');
    let missing = if ended { "" } else { ";" };
    let sql = format!("{sql}{missing}{rest}");
    let sql = sql.trim();
    if migration.outside {
        format!("-- {name}\n{sql}\n\n")
    } else {
        format!("-- {name}\nBEGIN;\n{sql}\nCOMMIT;\n\n")
    }
}

fn print(text: &str) -> Result<(), Ended> {
    process::print(text)
        .map_err(|met| Ended::failed("migration run failed").with("error", error_message(&met)))
}

#[cfg(test)]
mod tests {
    use super::super::migration::Down;
    use super::*;

    #[test]
    fn a_part_is_printed_with_its_last_statement_ended() {
        let migration = |sql, outside| Migration {
            name: "1_a",
            unfinished: false,
            outside,
            replaces: &[],
            up: Part {
                sql,
                line: 1,
                statements: &[(0, 8)],
            },
            down: Down::Never { why: "" },
        };
        for (sql, printed) in [
            ("SELECT 1; -- one\n", "SELECT 1; -- one"),
            ("SELECT 1 -- one\n", "SELECT 1; -- one"),
        ] {
            let one = migration(sql, false);
            assert_eq!(
                as_it_runs(&one, &one.up),
                format!("-- 1_a\nBEGIN;\n{printed}\nCOMMIT;\n\n")
            );
            let one = migration(sql, true);
            assert_eq!(as_it_runs(&one, &one.up), format!("-- 1_a\n{printed}\n\n"));
        }
    }
}
