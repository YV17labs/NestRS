use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::error::{CliError, CliResult, FileAction};
use crate::lint::{Breach, Finding, scan};

use super::resolve_start;

pub(crate) struct LintOptions {
    pub path: Option<PathBuf>,
}

/// Read every `src/` file under the given root and report each name that does
/// not lead to its file, each file whose stem reaches nothing it declares, and
/// each path climbing more than one level.
///
/// A caller that wants the findings as data calls [`crate::lint::scan`].
pub(crate) fn run(opts: LintOptions) -> CliResult<()> {
    let scan = scan(&resolve_start(opts.path))?;

    println!("nestrs lint");
    println!();
    if let Some((path, source)) = scan.unreadable.into_iter().next() {
        return Err(CliError::File {
            action: FileAction::Read,
            path,
            source,
        });
    }
    if scan.findings.is_empty() && scan.unparsable.is_empty() {
        println!(
            "  every one of the {} files checked is named for what it declares, \
             and no path climbs more than one level",
            scan.checked,
        );
        return Ok(());
    }

    for finding in &scan.findings {
        println!("  {finding}");
        println!();
    }
    for (path, refused) in &scan.unparsable {
        // The parser counts columns from zero; a location reads from one, as
        // rustc writes it.
        let at = refused.span().start();
        println!(
            "  {}:{}:{}\n    does not parse: {refused}\n    \
             a file the parser refuses is a file no rule could judge",
            path.display(),
            at.line,
            at.column + 1,
        );
        println!();
    }
    let (paths, names): (Vec<&Finding>, Vec<&Finding>) = scan
        .findings
        .iter()
        .partition(|finding| matches!(finding.breach, Breach::Climb { .. }));
    let mut failed = Vec::new();
    let n = names.len();
    if n > 0 {
        let files: BTreeSet<_> = names.iter().map(|f| &f.path).collect();
        failed.push(format!(
            "{n} {} the naming law in {} of the {} files checked",
            if n == 1 { "name breaks" } else { "names break" },
            files.len(),
            scan.checked,
        ));
    }
    let n = paths.len();
    if n > 0 {
        failed.push(format!(
            "{n} {} more than one level",
            if n == 1 { "path climbs" } else { "paths climb" },
        ));
    }
    let unparsable = scan.unparsable.len();
    if unparsable > 0 {
        failed.push(format!(
            "{unparsable} {} not parse",
            if unparsable == 1 {
                "file does"
            } else {
                "files do"
            },
        ));
    }
    Err(CliError::Anyhow(anyhow::anyhow!("{}", failed.join("; "))))
}
