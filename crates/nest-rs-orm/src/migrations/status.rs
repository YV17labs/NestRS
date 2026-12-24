//! What a run would do, printed: `status`, and `up` and `down` with `--dry-run`. None of
//! it takes the lock or writes anything.

use std::io::Write as _;

use nest_rs_core::__private::{LineSafe, flush_console};
use nest_rs_core::error_message;

use super::ended::Ended;
use super::migration::{Migration, Part};
use super::plan;
use super::run::Run;

impl Run {
    pub(crate) async fn status(&mut self) -> Result<(), Ended> {
        let records = self.records().await?;
        let mut files = plan::by_name(self.list);
        let mut lines = Vec::new();
        let mut pending = 0;
        for record in &records {
            let file = files.remove(record.name.as_str());
            let state = match file {
                None => "unknown",
                Some(_) if record.interrupted => "interrupted",
                Some(file) if file.checksum() != record.checksum => "changed",
                Some(_) => "applied",
            };
            let more = if state == "interrupted" {
                pending += 1;
                format!("began {}", record.at)
            } else {
                format!("{}, {}", record.at, record.environment)
            };
            lines.push((record.name.as_str(), state, more));
        }
        pending += files.len();
        lines.extend(files.into_iter().map(|(name, file)| {
            let more = if file.outside {
                "outside a transaction"
            } else {
                ""
            };
            (name, "pending", more.to_owned())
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
        let plan = plan::up(self.list, &self.records().await?, to).map_err(Ended::refused)?;
        let mut text = String::new();
        for (migration, interrupted) in plan.to_apply {
            if interrupted && let Some(part) = migration.undone_by() {
                text += &as_it_runs(migration, part);
            }
            text += &as_it_runs(migration, &migration.up);
        }
        print(&text)
    }

    pub(crate) async fn dry_down(&mut self, steps: usize) -> Result<(), Ended> {
        let plan = plan::down(self.list, &self.records().await?, steps).map_err(Ended::refused)?;
        let undone = plan
            .into_iter()
            .filter_map(|(migration, _)| Some(as_it_runs(migration, migration.undone_by()?)));
        print(&undone.collect::<String>())
    }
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

/// On stdout, after the lines the console still holds.
fn print(text: &str) -> Result<(), Ended> {
    flush_console();
    let mut out = std::io::stdout().lock();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    written.map_err(|met| Ended::failed("migration run failed").with("error", error_message(&met)))
}

#[cfg(test)]
mod tests {
    use super::super::migration::Down;
    use super::*;

    #[test]
    fn a_part_is_printed_with_its_last_statement_ended() {
        let migration = |sql, outside| Migration {
            name: "1_a",
            outside,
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
