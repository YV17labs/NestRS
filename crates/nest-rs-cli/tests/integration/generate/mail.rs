//! `nestrs g mail` — a mail beside its HTML in a feature's `mails/`, and the layout around them.

use std::fs;
use std::time::SystemTime;

use crate::harness::{files_under, run_err, run_ok, write_fake_workspace};

#[test]
fn a_mail_joins_its_feature_beside_its_html() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    let printed = run_ok(dir.path(), &["g", "mail", "posts/post_published"]);
    assert!(
        printed.contains("`cargo test -p features post_published` draws"),
        "{printed}"
    );
    let written = "let mail = PostPublishedMail { … }.to(address)?;";
    assert!(printed.contains(written), "{printed}");
    run_ok(dir.path(), &["g", "mail", "posts/WelcomeMail"]);

    let features = dir.path().join("crates/features");
    let read = |path: &str| fs::read_to_string(features.join(path)).expect(path);
    let mail = read("src/posts/mails/post_published.rs");
    assert!(
        mail.contains("#[mail(subject = \"Post published\", html)]\npub struct PostPublishedMail"),
        "{mail}"
    );
    let html = read("src/posts/mails/post_published.html");
    assert!(
        html.starts_with("<h1>Post published</h1>\n<p>Hello {{ name }},"),
        "{html}"
    );
    assert!(read("src/posts/mails/welcome.rs").contains("pub struct WelcomeMail {"));
    let mails = read("src/posts/mails/mod.rs");
    for line in ["mod post_published;", "pub use welcome::WelcomeMail;"] {
        assert!(mails.contains(line), "{mails}");
    }
    let port = read("src/posts/mod.rs");
    for line in [
        "mod mails;",
        "pub use mails::PostPublishedMail;",
        "pub use mails::WelcomeMail;",
    ] {
        assert_eq!(port.matches(line).count(), 1, "{port}");
    }
    let manifest: toml_edit::DocumentMut = read("Cargo.toml").parse().expect("a manifest");
    for (table, feature) in [("dependencies", "mail"), ("dev-dependencies", "testing")] {
        let features = manifest[table]["nest-rs"]["features"]
            .as_array()
            .expect(table);
        assert!(
            features.iter().any(|it| it.as_str() == Some(feature)),
            "{manifest}"
        );
    }
}

/// `#[mail]` reads its template off its type's name, with its own copy of the rule.
#[test]
fn a_mail_s_files_are_named_as_its_type_reads_them() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    let mails = dir.path().join("crates/features/src/posts/mails");
    for (name, declared) in [
        ("code_2fa", "Code2fa"),
        ("step-2", "Step2"),
        ("a_b", "Ab"),
        ("HTTPReport", "HttpReport"),
    ] {
        run_ok(dir.path(), &["g", "mail", &format!("posts/{name}")]);
        let stem = nest_rs_codegen::snake_case(declared);
        assert!(mails.join(format!("{stem}.html")).is_file(), "{name}");
        let mail = fs::read_to_string(mails.join(format!("{stem}.rs"))).expect(name);
        assert!(mail.contains(&format!("struct {declared}Mail")), "{mail}");
    }
    run_ok(dir.path(), &["lint"]);
}

#[test]
fn a_mail_that_cannot_be_named_or_placed_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "feature", "posts"]);
    run_ok(dir.path(), &["g", "mail", "posts/welcome"]);
    let before = files_under(dir.path());
    for (args, refusal) in [
        (
            &["posts"][..],
            "write `<feature>/<name>`, `posts/post_published`",
        ),
        (&["posts/a/b"], "a name must not contain path separators"),
        (&["posts/2fa"], "`2fa` is no name of a file"),
        (&["posts/config"], "`config` is reserved"),
        (&["orders/shipped"], "feature `orders` not found"),
        (&["posts/welcome"], "mails/welcome.rs"),
        (&["posts/receipt", "--layout"], "cannot be used with"),
        (&[], "<TARGET>"),
    ] {
        let refused = run_err(dir.path(), &[&["g", "mail"], args].concat());
        assert!(refused.contains(refusal), "{args:?}: {refused}");
    }
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");

    run_ok(dir.path(), &["g", "feature", "orders"]);
    let orders = dir.path().join("crates/features/src/orders");
    let index = fs::read_to_string(orders.join("mod.rs")).expect("a port");
    fs::write(orders.join("mod.rs"), format!("mod mail;\n{index}")).expect("written");
    fs::write(orders.join("mail.rs"), "").expect("written");
    let refused = run_err(dir.path(), &["g", "mail", "orders/shipped"]);
    for home in ["orders/mail.rs` holds", "`mails/<name>.rs`"] {
        assert!(refused.contains(home), "{refused}");
    }
}

/// Cargo builds a crate again when a file it was built from is newer, and a layout it was built
/// without is none of them.
#[test]
fn the_layout_is_written_once_and_the_mails_are_built_again_in_it() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let lib = dir.path().join("crates/features/src/lib.rs");
    let saved = || {
        fs::metadata(&lib)
            .and_then(|it| it.modified())
            .expect("saved")
    };
    let file = fs::File::options().append(true).open(&lib).expect("there");
    file.set_modified(SystemTime::UNIX_EPOCH)
        .expect("an old file");

    run_ok(dir.path(), &["g", "mail", "--layout", "--dry-run"]);
    assert_eq!(saved(), SystemTime::UNIX_EPOCH, "a dry run writes nothing");
    run_ok(dir.path(), &["g", "mail", "--layout"]);

    assert!(saved() > SystemTime::UNIX_EPOCH);
    let layout = dir.path().join("crates/features/src/mails/layout.html");
    let written = fs::read_to_string(&layout).expect("a layout");
    assert_eq!(written.matches("{{ content }}").count(), 1, "{written}");
    let refused = run_err(dir.path(), &["g", "mail", "--layout"]);
    assert!(refused.contains("layout.html"), "{refused}");
}
