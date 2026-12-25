//! `nestrs g mail <feature>/<name>` — a mail in the `mails/` of an existing feature: its type, the
//! HTML it is written in beside it, and a test that draws it for a browser.
//!
//! `nestrs g mail --layout` writes `src/mails/layout.html`, what stands around each mail in place
//! of the framework's own.

use std::fs::File;
use std::path::PathBuf;
use std::time::SystemTime;

use super::cargo::{MAIL, TESTING, ensure_dev_deps, ensure_features_deps, ensure_workspace_deps};
use super::port::Port;
use super::support::finish;
use crate::commands::resolve_start;
use crate::context::{Context, NestrsWorkspace};
use crate::error::{CliError, CliResult, FileAction};
use crate::naming::{Names, validate_feature_name};
use crate::scaffold::{Renderer, Scaffold, ensure_lines};
use crate::templates::mail;

/// Write the mail `target` names, `<feature>/<name>`, or the layout where it names none.
pub(crate) fn run(target: Option<&str>, path: Option<PathBuf>, dry_run: bool) -> CliResult<()> {
    let ctx = Context::detect(&resolve_start(path))?;
    let ws = ctx.workspace.ok_or(CliError::NotNestrsWorkspace)?;
    match target {
        Some(target) => write(&ws, target, dry_run),
        None => write_layout(&ws, dry_run),
    }
}

/// The feature `target` names, and the mail's own name, `Mail` left out where it is said.
fn parse(target: &str) -> CliResult<(Names, Names)> {
    let Some((feature, name)) = target.split_once('/') else {
        return Err(CliError::InvalidMailTarget(target.to_owned()));
    };
    let name = Names::parse(name).snake;
    let name = name.strip_suffix("_mail").unwrap_or(&name);
    for segment in [feature, name] {
        validate_feature_name(segment).map_err(CliError::InvalidFeatureName)?;
    }
    // Read back off its type, as `#[mail]` finds its template: `Code2faMail` is in `code2fa.html`.
    let name = Names::parse(&Names::parse(name).pascal);
    Ok((Names::parse(feature), name))
}

fn write(ws: &NestrsWorkspace, target: &str, dry_run: bool) -> CliResult<()> {
    let (feature, name) = parse(target)?;
    let feature = &feature.snake;
    if !ws.feature_exists(feature) {
        return Err(CliError::FeatureNotFound {
            name: feature.clone(),
        });
    }
    let root = ws.feature_root(feature);
    let port = Port::read(&root, &Names::parse(feature))?;
    if let Some(mail) = port.index("mail") {
        return Err(CliError::LoneMail(mail.to_path_buf()));
    }
    let (stem, mail) = (&name.snake, format!("{}Mail", name.pascal));

    // `post_published` opens its subject as a sentence, `Post published`.
    let (first, rest) = stem.split_at(1);
    let subject = first.to_uppercase() + &rest.replace('_', " ");
    let r = Renderer::new(&name).with("subject", subject);
    let mails = root.join("mails");
    let lines = [format!("mod {stem};"), format!("pub use {stem}::{mail};")];
    let mut s = Scaffold::new();
    match port.index("mails") {
        Some(index) => s.edit(index, ensure_lines(lines.to_vec())),
        None => s.create(mails.join("mod.rs"), lines.join("\n\n") + "\n"),
    };
    s.create(mails.join(format!("{stem}.rs")), r.render(mail::MAIL));
    s.create(mails.join(format!("{stem}.html")), r.render(mail::HTML));
    let lines = vec!["mod mails;".to_owned(), format!("pub use mails::{mail};")];
    s.edit(root.join("mod.rs"), ensure_lines(lines));
    s.edit_manifest(
        ws.root.join("Cargo.toml"),
        ensure_workspace_deps(vec![&MAIL]),
    );
    s.edit_manifest(
        ws.features_cargo(),
        ensure_features_deps(vec![&MAIL]).and(ensure_dev_deps(vec![&TESTING])),
    );
    finish(
        s,
        dry_run,
        &ws.root,
        &format!("mail `{mail}` in `{feature}`"),
    )?;

    println!();
    println!("Next steps:");
    println!("  1. Write it in `crates/features/src/{feature}/mails/{stem}.html`, and look at it:");
    println!("     `cargo test -p features {stem}` draws `target/mail/{mail}.html`, which a");
    println!("     browser shows again at each run.");
    println!("  2. Send it, from a service injecting `Jobs` or `Mailer`:");
    println!("       let mail = {mail} {{ … }}.to(address)?;");
    println!("       self.jobs.push(MailQueue, mail).await?;   with the transaction around it");
    println!("       self.mailer.send(mail).await?;            at once");
    println!("     `nestrs docs mail` says what the app imports for each.");
    Ok(())
}

fn write_layout(ws: &NestrsWorkspace, dry_run: bool) -> CliResult<()> {
    let folder = ws.root.file_name().unwrap_or_default().to_string_lossy();
    let product = Names::parse(&folder);
    let r = Renderer::new(&product).with("product", product.pascal.clone());
    let mut s = Scaffold::new();
    s.create(
        ws.features_root().join("mails/layout.html"),
        r.render(mail::LAYOUT),
    );
    finish(s, dry_run, &ws.root, "the layout of every mail")?;
    if !dry_run {
        // Cargo follows the files a crate was built from, and this one was not among them.
        let lib = ws.features_lib();
        File::options()
            .append(true)
            .open(&lib)
            .and_then(|lib| lib.set_modified(SystemTime::now()))
            .map_err(CliError::file(FileAction::Write, &lib))?;
    }

    println!();
    println!("Next step:");
    println!(
        "  Its color, its name and its link are yours to write. A rule of its `<style>` stands"
    );
    println!("  over the framework's: `.button {{ border-radius: 0; }}`.");
    Ok(())
}
