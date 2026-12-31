use std::path::{Path, PathBuf};

use super::climb::climbs;
use super::evidence::Source;
use super::modules::{Modules, canonical};
use super::role::{Package, Place, Role, judge, readings};
use super::{Breach, Finding};
use crate::context::opens_a_workspace;
use crate::error::CliResult;
use crate::naming::{reserved_category, to_kebab};

/// Directories a scan never descends into: sea-orm fixes migration filenames to
/// `m<date>_<name>`.
const SKIPPED: &[&str] = &["target", ".git", "node_modules", "migrations"];

/// What one scan found, and how much it looked at.
///
/// `checked` tells an empty finding list apart from a walk that read nothing.
#[derive(Debug, Default)]
pub struct Scan {
    /// Files the naming law judges: those declaring a type, an alias included.
    pub checked: usize,
    /// Every type whose name and file do not lead to each other, and every file
    /// that declares no type of its role, or nothing its stem reaches, and every
    /// path climbing more than one level: by file, its names before its paths.
    pub findings: Vec<Finding>,
    /// Every directory the walk could not list, and every file the rules would read that it
    /// could not, with the system's answer: a file left unread is a file left unjudged.
    pub unreadable: Vec<(PathBuf, std::io::Error)>,
    /// Every file the rules would read that Rust's parser refuses, relative to
    /// the root the scan was given, with where it stopped: a file left unparsed
    /// is a file left unjudged.
    pub unparsable: Vec<(PathBuf, syn::Error)>,
}

/// Walk every `src/` file under `root` and read each type's name against the
/// file it stands in, and each path against the module it stands in. A
/// manifest that does not read fails it. A file only a `#[cfg(test)]` leads to answers for
/// neither, and a workspace inside the one read answers for itself.
pub fn scan(root: &Path) -> CliResult<Scan> {
    let mut walked = Walked::default();
    walk(root, None, false, &mut walked)?;
    let Walked {
        files,
        modules,
        unreadable,
    } = walked;
    let mut out = Scan {
        unreadable,
        ..Scan::default()
    };
    let built = modules.built();
    for (path, place, read) in files {
        let by_folder = place.module_path();
        let Some(module) = built.module(&canonical(&path), by_folder.clone()) else {
            continue;
        };
        let read = if read.is_ok() && module != by_folder {
            parse(&path).map(|file| judged(&place, &path, &file, module))
        } else {
            read
        };
        let relative = path.trim_prefix(root);
        match read {
            Ok(Judged { named, breaches }) => {
                out.checked += usize::from(named);
                out.findings
                    .extend(breaches.into_iter().map(|breach| Finding {
                        path: relative.to_path_buf(),
                        breach,
                    }));
            }
            Err(Unjudged::Unparsable(refused)) => {
                out.unparsable.push((relative.to_path_buf(), refused));
            }
            Err(Unjudged::Unreadable(refused)) => out.unreadable.push((path, refused)),
        }
    }
    out.findings.sort_by(|a, b| a.path.cmp(&b.path));
    out.unparsable.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// What a walk read, before it is known which files are a test's and which module each is.
#[derive(Default)]
struct Walked {
    /// Each judged as it was read, as the module its folder makes of it: a tree kept until
    /// its `mod`s are known would hold every source at once.
    files: Vec<(PathBuf, Place, Result<Judged, Unjudged>)>,
    modules: Modules,
    unreadable: Vec<(PathBuf, std::io::Error)>,
}

/// What the rules say of one file.
struct Judged {
    /// Whether the naming law judges it: it declares a type.
    named: bool,
    breaches: Vec<Breach>,
}

/// Why no rule judged a file.
enum Unjudged {
    Unreadable(std::io::Error),
    Unparsable(syn::Error),
}

/// `package` is carried down from the innermost `src/` entered: only source is judged, and a
/// `tests/` tree names its files for the `src/` concern they cover. `inside` says a folder
/// above, from the scan's root, opens a workspace.
fn walk(dir: &Path, package: Option<&Package>, inside: bool, out: &mut Walked) -> CliResult<()> {
    let opens = opens_a_workspace(dir)?;
    if opens && inside {
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            out.unreadable.push((dir.to_path_buf(), e));
            return Ok(());
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                out.unreadable.push((dir.to_path_buf(), e));
                continue;
            }
        };
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `file_type` does not follow symlinks: a symlinked tree is judged where it
        // really lives, once.
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if !SKIPPED.contains(&name) && !name.starts_with('.') {
                let entered = (name == "src").then(|| Package::of(&path)).transpose()?;
                walk(&path, entered.as_ref().or(package), inside || opens, out)?;
            }
        } else if let Some(package) = package
            && name.ends_with(".rs")
        {
            inspect(path, package, out);
        }
    }
    Ok(())
}

fn inspect(path: PathBuf, package: &Package, out: &mut Walked) {
    let Some(place) = Place::of(&path, package) else {
        return;
    };
    let read = parse(&path);
    if let Ok(file) = &read {
        out.modules.add(&path, place.module_path(), file);
    }
    if !place.is_unread() {
        let judged = read.map(|file| judged(&place, &path, &file, place.module_path()));
        out.files.push((path, place, judged));
    }
}

/// Rust's own parser, not a scan: this crate ships a `pub struct` inside a template string.
fn parse(path: &Path) -> Result<syn::File, Unjudged> {
    let source = std::fs::read_to_string(path).map_err(Unjudged::Unreadable)?;
    syn::parse_file(&source).map_err(Unjudged::Unparsable)
}

/// `module` is the one the file is, from its crate's root.
fn judged(place: &Place, path: &Path, file: &syn::File, module: Vec<String>) -> Judged {
    let mut named = false;
    let mut breaches = Vec::new();
    if place.names_a_type() {
        let source = Source::read(file);
        if !source.types.is_empty() {
            named = true;
            breaches = judge(place, &source, &module);
            if breaches.is_empty() && is_a_slot(path, &place.stem, &source) {
                breaches.push(Breach::Slot {
                    declared: source.vocabulary,
                });
            }
        }
    }
    breaches.extend(climbs(file, module));
    Judged { named, breaches }
}

/// Whether a vocabulary file's stem reaches nothing the file declares. A role's
/// file and a plural folder's are [`judge`]'s.
fn is_a_slot(path: &Path, stem: &str, source: &Source) -> bool {
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if Role::of_stem(stem).is_some()
        || reserved_category(stem) == Some("roles")
        || reserved_category(folder) == Some("plurals")
        || source.vocabulary.is_empty()
    {
        return false;
    }

    // A folder also reaches its singular: `duties/capability.rs` holds `Duty`.
    let folders = readings(folder);
    let mut subject: Vec<&str> = stem.split('_').collect();
    if folder != "src" {
        subject.extend(folders.iter().flat_map(|folder| folder.split('_')));
    }
    let paired = source.types.iter().any(|ty| {
        words_of(&ty.name)
            .iter()
            .any(|word| subject.iter().any(|stem_word| reach(stem_word, word)))
    });
    // Where the stem names what a caller *calls*, the types beside it are that
    // procedure's vocabulary rather than the file's subject.
    !paired && !source.exports_fn
}

/// `RedisQueueProducer` → `["redis", "queue", "producer"]`, through the same
/// case splitter `nestrs new` derives a crate name with.
fn words_of(ty: &str) -> Vec<String> {
    to_kebab(ty).split('-').map(str::to_owned).collect()
}

/// Whether two words reach each other. Deliberately loose — the rule refuses
/// only the file that reaches *nothing*, so every near miss is a pass:
///
/// - a compound contains the other word (`part` in `multipart`);
/// - an inflection shares a root (`scope` / `scoped`, `log` / `logging`);
/// - an abbreviation is a subsequence from the same letter (`ctx` / `context`).
fn reach(a: &str, b: &str) -> bool {
    a == b
        || (a.len() >= 2 && b.contains(a))
        || (b.len() >= 2 && a.contains(b))
        || a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count() >= 4
        || abbreviates(a, b)
        || abbreviates(b, a)
}

fn abbreviates(short: &str, long: &str) -> bool {
    if short.len() < 2 || long.len() < 4 || short.len() >= long.len() {
        return false;
    }
    if short.as_bytes()[0] != long.as_bytes()[0] {
        return false;
    }
    let mut rest = long.chars();
    short.chars().all(|c| rest.any(|d| d == c))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::lint::{Fact, Holder, Home};

    #[test]
    fn a_word_reaches_its_own_inflections_compounds_and_abbreviation() {
        assert!(reach("scope", "scoped"));
        assert!(reach("logging", "log"));
        assert!(reach("multipart", "part"));
        assert!(reach("context", "ctx"));
        assert!(reach("id", "ids"));
    }

    #[test]
    fn a_word_reaches_nothing_it_shares_no_root_with() {
        assert!(!reach("principal", "desk"));
        assert!(!reach("principal", "operator"));
        assert!(!reach("rate", "throttle"));
    }

    #[test]
    fn a_type_splits_into_the_words_a_stem_is_matched_against() {
        assert_eq!(
            words_of("RedisQueueProducer"),
            ["redis", "queue", "producer"]
        );
        assert_eq!(words_of("Repo"), ["repo"]);
    }

    fn scan_one(dir: &Path, name: &str, body: &str) -> Scan {
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join(name), body).unwrap();
        scan(dir).unwrap()
    }

    #[test]
    fn a_climbing_path_is_refused_in_every_source_but_a_test_s() {
        for (file, rooted) in [
            ("lib.rs", Some("crate::Above")),
            ("main.rs", Some("crate::Above")),
            ("posts/mod.rs", Some("crate::posts::Above")),
            ("posts/entity.rs", Some("crate::posts::entity::Above")),
            (
                "posts/entities/mod.rs",
                Some("crate::posts::entities::Above"),
            ),
            (
                "posts/entities/post.rs",
                Some("crate::posts::entities::post::Above"),
            ),
            ("posts/constants.rs", Some("crate::posts::constants::Above")),
            (
                "type/http/controller.rs",
                Some("crate::r#type::http::controller::Above"),
            ),
            ("gen/mod.rs", Some("crate::r#gen::Above")),
            ("testing.rs", None),
            ("posts/tests.rs", None),
            ("posts/tests/post.rs", None),
            ("bin/seed.rs", None),
        ] {
            let scan = scan_tree(&BTreeMap::from([(
                format!("crates/features/src/{file}"),
                vec!["mod a { mod b { use super::super::Above; } }".to_owned()],
            )]));
            let paths: Vec<&str> = scan
                .findings
                .iter()
                .map(|finding| match &finding.breach {
                    Breach::Climb { rooted, .. } => rooted.as_str(),
                    other => panic!("{file}: {other:?}"),
                })
                .collect();
            assert_eq!(paths, Vec::from_iter(rooted), "{file}");
            assert_eq!(scan.checked, 0, "{file}");
        }
    }

    /// A path counts from the module its file is, which the `mod`s leading to it say: a
    /// `#[path]` sets it apart from the folder it stands in.
    #[test]
    fn a_path_counts_from_the_module_a_mod_makes_of_its_file() {
        const WRITER: &str = "use super::super::orgs::Org;";
        for (tree, rooted) in [
            (
                &[
                    (
                        "posts/mod.rs",
                        "#[path = \"legacy/writer.rs\"]\nmod writer;",
                    ),
                    ("posts/legacy/writer.rs", WRITER),
                ][..],
                Some("crate::orgs::Org"),
            ),
            (
                &[
                    (
                        "posts/http/mod.rs",
                        "#[path = \"../../writer.rs\"]\nmod writer;",
                    ),
                    ("writer.rs", WRITER),
                ],
                Some("crate::posts::orgs::Org"),
            ),
            (
                &[
                    (
                        "posts/mod.rs",
                        "#[path = \"legacy/writer.rs\"]\nmod r#match;",
                    ),
                    ("posts/legacy/writer.rs", "mod row;"),
                    (
                        "posts/legacy/row.rs",
                        "mod inner {\n    use super::super::Org;\n}",
                    ),
                ],
                Some("crate::posts::r#match::Org"),
            ),
            (
                &[
                    (
                        "posts/mod.rs",
                        "mod inner {\n    #[path = \"writer.rs\"]\n    mod r#match;\n}",
                    ),
                    (
                        "posts/inner/writer.rs",
                        "mod a { mod b { use super::super::Org; } }",
                    ),
                ],
                Some("crate::posts::inner::r#match::Org"),
            ),
            // Above its crate's root.
            (
                &[
                    ("lib.rs", "#[path = \"posts/http/writer.rs\"]\nmod writer;"),
                    ("posts/http/writer.rs", WRITER),
                ],
                None,
            ),
            // The module its folder makes of it, where a `mod` says that one too.
            (
                &[
                    (
                        "lib.rs",
                        "mod posts;\n#[path = \"posts/writer.rs\"]\nmod legacy;",
                    ),
                    ("posts/mod.rs", "mod writer;"),
                    ("posts/writer.rs", WRITER),
                ],
                Some("crate::orgs::Org"),
            ),
            // The build's own, where a test names the file too.
            (
                &[
                    ("lib.rs", "#[path = \"posts/http/writer.rs\"]\nmod writer;"),
                    ("posts/mod.rs", "#[cfg(test)]\nmod http;"),
                    ("posts/http/mod.rs", "mod writer;"),
                    ("posts/http/writer.rs", "mod row { use super::super::Org; }"),
                ],
                Some("crate::Org"),
            ),
            // One root leads to it by its folder, as `mod x;` beside a crate's root does.
            (
                &[
                    ("tool.rs", "mod writer;"),
                    ("writer.rs", "mod row { use super::super::Org; }"),
                ],
                Some("crate::Org"),
            ),
            // What a binary of `src/bin/` declares, a crate of its own.
            (
                &[
                    ("bin/seed.rs", "#[path = \"../writer.rs\"]\nmod writer;"),
                    ("writer.rs", WRITER),
                ],
                None,
            ),
            (
                &[
                    ("bin/seed/main.rs", "mod args;"),
                    (
                        "bin/seed/args.rs",
                        "#[path = \"../../writer.rs\"]\nmod writer;",
                    ),
                    ("writer.rs", WRITER),
                ],
                Some("crate::orgs::Org"),
            ),
            // Two files each leading to the other.
            (
                &[
                    ("posts/mod.rs", "mod a;"),
                    ("posts/a.rs", "#[path = \"b.rs\"]\nmod b;"),
                    (
                        "posts/b.rs",
                        "#[path = \"a.rs\"]\nmod a;\nuse super::super::orgs::Org;",
                    ),
                ],
                Some("crate::posts::orgs::Org"),
            ),
        ] {
            let files = tree
                .iter()
                .map(|(path, source)| {
                    let path = format!("crates/features/src/{path}");
                    (path, vec![(*source).to_owned()])
                })
                .collect();
            let scan = scan_tree(&files);
            let paths: Vec<&str> = scan
                .findings
                .iter()
                .map(|finding| match &finding.breach {
                    Breach::Climb { rooted, .. } => rooted.as_str(),
                    other => panic!("{tree:?}: {other:?}"),
                })
                .collect();
            assert_eq!(paths, Vec::from_iter(rooted), "{tree:?}");
        }
    }

    /// Breaks both rules.
    const JUDGED: &str = "pub struct DeskOperator;\nmod a { mod b { use super::super::Above; } }";

    /// Declares a module, and does not parse.
    const HALF: &str = "mod user;\nfn half(";

    /// A file every way to which passes a `#[cfg(test)]` is a test's, wherever that gate
    /// stands; one another way leads to, or none, is not.
    #[test]
    fn a_file_only_a_test_leads_to_is_judged_by_no_rule() {
        let gated: &[&[(&str, &str)]] = &[
            &[
                ("posts/http/mod.rs", "#[cfg(test)]\nmod fixtures;"),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                (
                    "posts/http/mod.rs",
                    "#[cfg(all(unix, all(test)))]\nmod fixtures;",
                ),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                ("posts/http.rs", "#[cfg(test)]\nmod fixtures;"),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                ("posts/mod.rs", "#[cfg(test)]\nmod fixtures;"),
                ("posts/fixtures/mod.rs", "mod user;"),
                ("posts/fixtures/user.rs", JUDGED),
            ],
            &[
                (
                    "posts/mod.rs",
                    "#[cfg(test)]\nmod checks {\n    mod user;\n}",
                ),
                ("posts/checks/user.rs", JUDGED),
            ],
            &[
                (
                    "posts/mod.rs",
                    "mod inner {\n    #[cfg(test)]\n    mod user;\n}",
                ),
                ("posts/inner/user.rs", JUDGED),
            ],
            &[
                (
                    "posts/service.rs",
                    "#[cfg(test)]\n#[path = \"service_checks.rs\"]\nmod checks;",
                ),
                ("posts/service_checks.rs", "mod user;"),
                ("posts/user.rs", JUDGED),
            ],
            &[
                ("posts/mod.rs", "mod fixtures;"),
                ("posts/fixtures/mod.rs", "#![cfg(test)]\nmod user;"),
                ("posts/fixtures/user.rs", JUDGED),
            ],
            &[
                ("lib.rs", "#[cfg(test)]\nmod testing;"),
                ("testing.rs", "mod user;"),
                ("testing/user.rs", JUDGED),
            ],
            &[
                ("posts/mod.rs", "#[cfg(test)]\nmod r#match;"),
                ("posts/match.rs", JUDGED),
            ],
            &[
                ("posts/mod.rs", "#[cfg(test)]\nmod fixtures;"),
                ("posts/fixtures.rs", HALF),
            ],
        ];
        let built: &[&[(&str, &str)]] = &[
            &[
                ("posts/http/mod.rs", "mod fixtures;"),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                ("posts/http/mod.rs", "#[cfg(not(test))]\nmod fixtures;"),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                (
                    "posts/http/mod.rs",
                    "#[cfg(all(unix, any(test, feature = \"fixtures\")))]\nmod fixtures;",
                ),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                (
                    "posts/http/mod.rs",
                    "#[cfg(any(test, feature = \"fixtures\"))]\nmod fixtures;",
                ),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                (
                    "posts/http/mod.rs",
                    "#[cfg(test)]\npub mod fixtures;\n#[cfg(not(test))]\nmod fixtures;",
                ),
                ("posts/http/fixtures.rs", JUDGED),
            ],
            &[
                ("lib.rs", "#[cfg(test)]\nmod fixtures;"),
                ("main.rs", "mod fixtures;"),
                ("fixtures.rs", JUDGED),
            ],
            &[("posts/fixtures.rs", JUDGED)],
            &[
                (
                    "posts/mod.rs",
                    "#[cfg(test)]\nmod fixtures;\n#[path = \"fixtures/user.rs\"]\nmod user;",
                ),
                ("posts/fixtures/mod.rs", "mod user;"),
                ("posts/fixtures/user.rs", JUDGED),
            ],
            &[
                ("posts/mod.rs", "#[cfg(test)]\nmod fixtures;"),
                ("posts/fixtures.rs", HALF),
                ("posts/fixtures/user.rs", JUDGED),
            ],
        ];
        for (trees, findings, checked) in [(gated, 0, 0), (built, 2, 1)] {
            for tree in trees {
                let files = tree
                    .iter()
                    .map(|(path, source)| {
                        let path = format!("crates/features/src/{path}");
                        (path, vec![(*source).to_owned()])
                    })
                    .collect();
                let scan = scan_tree(&files);
                assert_eq!(
                    scan.findings.len(),
                    findings,
                    "{tree:?}: {:?}",
                    scan.findings
                );
                assert_eq!(scan.checked, checked, "{tree:?}");
            }
        }
    }

    #[test]
    fn a_test_s_file_that_is_no_text_fails_nothing() {
        for (index, unreadable) in [("#[cfg(test)]\nmod fixtures;", 0), ("mod fixtures;", 1)] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &[("src/posts/mod.rs", index)]);
            std::fs::write(dir.path().join("src/posts/fixtures.rs"), [0xff]).unwrap();
            let scan = scan(dir.path()).unwrap();
            assert_eq!(
                scan.unreadable.len(),
                unreadable,
                "{index}: {:?}",
                scan.unreadable
            );
        }
    }

    /// A file no rule reads leaves nothing unjudged in whatever state it is, a `mod` outside
    /// `#[cfg(test)]` leading to it or none.
    #[test]
    fn a_file_no_rule_reads_fails_nothing_half_written_or_no_text() {
        for file in [
            "testing.rs",
            "tests.rs",
            "posts/testing.rs",
            "posts/tests.rs",
            "posts/tests/post.rs",
            "bin/seed.rs",
            "bin/seed/main.rs",
        ] {
            for source in [HALF.as_bytes(), &[0xff]] {
                let dir = tempfile::tempdir().unwrap();
                let index = "mod testing;\nmod tests;";
                write(
                    &dir.path().join("src"),
                    &[("lib.rs", index), ("posts/mod.rs", index), (file, "")],
                );
                std::fs::write(dir.path().join("src").join(file), source).unwrap();
                let scan = scan(dir.path()).unwrap();
                assert!(scan.unparsable.is_empty(), "{file}: {:?}", scan.unparsable);
                assert!(scan.unreadable.is_empty(), "{file}: {:?}", scan.unreadable);
            }
        }
    }

    /// The files whose name the law asks nothing of: no name in them is refused, each of
    /// their paths is, and one the parser refuses is left unjudged like any other.
    #[test]
    fn a_file_answering_for_no_name_answers_for_its_paths() {
        for file in [
            "lib.rs",
            "main.rs",
            "build.rs",
            "inventory.rs",
            "posts/constants.rs",
            "posts/entity.rs",
            "posts/entities/post.rs",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = format!("crates/features/src/{file}");
            let source = "pub struct DeskOperator;\nmod a { mod b { use super::super::Above; } }";

            write(dir.path(), &[(&path, source)]);
            let read = scan(dir.path()).unwrap();
            assert!(
                matches!(
                    read.findings.as_slice(),
                    [Finding {
                        breach: Breach::Climb { .. },
                        ..
                    }]
                ),
                "{file}: {:?}",
                read.findings
            );
            assert_eq!(read.checked, 0, "{file}");

            write(dir.path(), &[(&path, "pub struct DeskOperator {")]);
            let half = scan(dir.path()).unwrap();
            let unparsable: Vec<&Path> =
                half.unparsable.iter().map(|(at, _)| at.as_path()).collect();
            assert_eq!(unparsable, [Path::new(&path)]);
        }
    }

    #[test]
    fn a_stem_that_reaches_nothing_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(dir.path(), "principal.rs", "pub struct DeskOperator;");
        assert_eq!(scan.checked, 1);
        assert_eq!(scan.findings.len(), 1);
        assert_eq!(scan.findings[0].path, Path::new("src/principal.rs"));
    }

    #[test]
    fn a_stem_the_type_reaches_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(dir.path(), "connection.rs", "pub struct RedisConnection;");
        assert!(scan.findings.is_empty());
    }

    #[test]
    fn a_stem_an_alias_reaches_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let body = "pub type Outcome = Result<Settled, Failure>;\npub struct Settled(());";
        let scan = scan_one(dir.path(), "outcome.rs", body);
        assert!(scan.findings.is_empty(), "{:?}", scan.findings);
    }

    /// `pin_project!` takes the type it projects as an item, which is the file's like any
    /// other: one its stem reaches, and one that leads to no other file.
    #[test]
    fn a_type_declared_in_a_macro_s_items_is_the_file_s() {
        let body = "pin_project! {\n    pub struct GuardedBody<B> { #[pin] inner: B }\n    \
                    impl<B> PinnedDrop for GuardedBody<B> { fn drop(this: Pin<&mut Self>) {} }\n\
                    }\nstruct Signal;";
        for (file, refused) in [("body.rs", 0), ("principal.rs", 1)] {
            let dir = tempfile::tempdir().unwrap();
            let scan = scan_one(dir.path(), file, body);
            assert_eq!(scan.findings.len(), refused, "{file}: {:?}", scan.findings);
        }
    }

    /// The crate of an edge declares what a host of it implements in the host's own file.
    #[test]
    fn a_host_s_file_holds_the_trait_a_host_implements() {
        for (file, declared, refused) in [
            ("controller.rs", "ControllerHost", 0),
            ("resolver.rs", "ResolverHost", 0),
            ("controller.rs", "ResolverHost", 1),
            ("controller.rs", "UsersControllerHost", 1),
            ("guard.rs", "GuardHost", 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let scan = scan_one(dir.path(), file, &format!("pub trait {declared} {{}}"));
            assert_eq!(scan.findings.len(), refused, "{file} {declared}");
        }
    }

    #[test]
    fn a_file_whose_principal_export_is_a_function_owes_no_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(
            dir.path(),
            "consume.rs",
            "pub enum Attempt { Done }\npub fn attempt() {}",
        );
        assert!(scan.findings.is_empty());
    }

    #[test]
    fn a_role_file_holding_no_type_of_its_role_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(dir.path(), "registry.rs", "pub struct GuardSpec;");
        assert_eq!(scan.checked, 1);
        let [finding] = scan.findings.as_slice() else {
            panic!("one file refused: {:?}", scan.findings);
        };
        let said = finding.to_string();
        assert!(
            said.contains("`registry.rs` declares `GuardSpec`, and no type ending in `Registry`"),
            "{said}"
        );
    }

    fn scan_at(dir: &Path, folder: &str, name: &str, body: &str) -> Scan {
        let at = dir.join("src").join(folder);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join(name), body).unwrap();
        scan(dir).unwrap()
    }

    #[test]
    fn a_plural_folder_reaches_the_singular_a_generator_names_its_types() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_at(
            dir.path(),
            "duties",
            "capability.rs",
            "#[capability]\npub struct Duty;",
        );
        assert_eq!(scan.checked, 1);
        assert!(scan.findings.is_empty(), "{:?}", scan.findings);
    }

    #[test]
    fn a_capability_named_for_what_it_grants_is_not_its_ports_own() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_at(
            dir.path(),
            "audio",
            "capability.rs",
            "#[capability]\npub struct Transcoding;",
        );
        assert_eq!(scan.findings.len(), 1);
        assert_eq!(scan.findings[0].path, Path::new("src/audio/capability.rs"));
    }

    #[test]
    fn a_file_the_parser_refuses_is_kept_with_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(
            dir.path(),
            "connection.rs",
            "pub struct RedisConnection;\nfn half(\n",
        );
        assert_eq!(scan.checked, 0);
        assert!(scan.findings.is_empty());
        let [(path, refused)] = scan.unparsable.as_slice() else {
            panic!("one file refused: {:?}", scan.unparsable);
        };
        assert_eq!(path, Path::new("src/connection.rs"));
        assert_eq!(refused.span().start().line, 2, "the delimiter left open");
    }

    #[test]
    fn a_declaration_inside_a_string_is_not_a_declaration() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_one(
            dir.path(),
            "resource.rs",
            "pub const TEMPLATE: &str = r#\"pub struct Model;\"#;",
        );
        assert_eq!(scan.checked, 0);
        assert!(scan.findings.is_empty());
    }

    /// Where a file stands: below `crates/features/src/`, or from the
    /// workspace's root where it opens with `@`. What it declares, a type's
    /// items in one chunk. What is refused of it, the fact and the remedy
    /// parted by ` => `, or nothing.
    type Row = (&'static str, &'static [&'static str], &'static str);

    /// Read with every name of the framework in scope.
    #[rustfmt::skip]
    const ROWS: &[Row] = &[
        ("chat/ws/gateway.rs", &["#[gateway] pub struct ChatSocket;"], "`ChatSocket` carries `#[gateway]` and does not end in `Gateway` => name it `ChatGateway` — a name's last word is its file"),
        ("chat/ws/gateway.rs", &["#[gateway] pub struct ChatWsGateway;"], "`ChatWsGateway` says its edge twice => name it `ChatGateway` — a gateway is the `ws` edge's alone"),
        ("chat/ws/gateway.rs", &["pub struct ChatState;"], "`gateway.rs` declares `ChatState`, and no type ending in `Gateway` => name the file for what it declares, or the type for its role"),
        ("chat/http/gateway.rs", &["#[gateway] pub struct ChatGateway;"], "`ChatGateway` stands in `http/` => move it to `chat/ws/gateway.rs` — a gateway is the `ws` edge's alone"),
        ("chat/gateway.rs", &["#[gateway] pub struct ChatGateway;"], "`ChatGateway` stands in no `ws/` => move it to `chat/ws/gateway.rs` — a gateway is the `ws` edge's alone"),
        ("users/http/controller.rs", &["#[controller] pub struct UsersHttpController;"], "`UsersHttpController` says its edge twice => name it `UsersController` — a controller is the `http` edge's alone"),
        ("orders/http/controller.rs", &["#[controller] pub struct OrderController;"], "`OrderController` does not open with `Orders`, its module's word => name it `OrdersController` — a name's first word is its module"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsV1Controller;", "#[controller] pub struct PostsV2Controller;"], ""),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct PostsAdminController;"], ""),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsAdminController;"], "`PostsAdminController` says more than its module and stands alone in its file => name it `PostsController`, or move it to a module of its own, `posts_admin/http/controller.rs` — a name holds what it takes, and nothing more"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct AdminController;"], "`AdminController` does not open with `Posts`, its module's word => name it `PostsAdminController`, or move it to a module of its own, `admin/http/controller.rs` — a name's first word is its module"),
        ("posts/http/controller.rs", &["#[controller] pub struct Controller;"], "`Controller` does not open with `Posts`, its module's word => name it `PostsController` — a name's first word is its module"),
        ("posts/http/controller.rs", &["#[controller] pub struct QueueController;"], "`QueueController` does not open with `Posts`, its module's word => name it `PostsController` — a name's first word is its module"),
        ("posts/http/controller.rs", &["#[controller] pub struct HttpController;"], "`HttpController` says its edge twice => name it `PostsController` — a controller is the `http` edge's alone"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsHttpV2Controller;"], "`PostsHttpV2Controller` says its edge twice => name it `PostsV2Controller` — a controller is the `http` edge's alone"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "pub struct TimingInterceptor; impl Interceptor for TimingInterceptor {}"], "`TimingInterceptor` stands in `controller.rs` => name it `TimingHttpInterceptor` in `posts/http/interceptors/timing.rs`, or name it `PostHttpInterceptor` in `posts/http/interceptor.rs` — a name's last word is its file"),
        ("authn/http/controller.rs", &["#[controller] pub struct DevTokenController;"], "`DevTokenController` does not open with `Authn`, its module's word => name it `AuthnController`, or move it to a module of its own, `dev_token/http/controller.rs` — a name's first word is its module"),
        ("posts/mcp/tool.rs", &["#[mcp] pub struct PostsTools;"], "`PostsTools` carries `#[mcp]` and does not end in `Tool` => name it `PostsTool` — a name's last word is its file"),
        ("posts/mcp/tool.rs", &["#[mcp] pub struct SearchHandler;"], "`SearchHandler` carries `#[mcp]` and does not end in `Tool` => name it `PostsTool` — a name's last word is its file"),
        ("posts/mcp/tool.rs", &["#[mcp] pub struct PostsTool;", "#[mcp] pub struct SearchHandler;"], "`SearchHandler` carries `#[mcp]` and does not end in `Tool` => name it `PostsSearchHandlerTool` — a name's last word is its file"),
        ("posts/module.rs", &["#[module] pub struct PostsHttpModule;"], "`PostsHttpModule` says `Http` and stands in no `http/` => move it to `posts/http/module.rs`, or name it `PostsModule` — a name says the edge it stands in"),
        ("posts/module.rs", &["#[module] pub struct PostsHttp;"], "`PostsHttp` carries `#[module]` and does not end in `Module` => name it `PostsHttpModule` in `posts/http/module.rs`, or `PostsModule` here — a name's last word is its file"),
        ("@apps/api/src/module.rs", &["#[module] pub struct AppModule;"], "`AppModule` does not open with `Api`, its module's word => name it `ApiModule` — a name's first word is its module"),
        ("@apps/api/src/bin/backfill.rs", &["#[module] pub struct BackfillModule;"], ""),
        ("@apps/api/src/bin/backfill/module.rs", &["#[module] pub struct JobsModule;"], ""),
        ("labels/bin/service.rs", &["#[injectable] pub struct LabelsService;"], "`LabelsService` does not open with `Bin`, its module's word => move it to `labels/service.rs`, or name it `BinService` — a name's first word is its module"),
        ("audit/http/interceptor.rs", &["pub struct AuditHttpV1Interceptor; impl Interceptor for AuditHttpV1Interceptor {}"], ""),
        ("audit/http/interceptor.rs", &["pub struct AuditInterceptor; impl Interceptor for AuditInterceptor {}"], "`AuditInterceptor` stands in `http/` and does not say so => name it `AuditHttpInterceptor` — any edge may hold an interceptor, so its name says which"),
        ("audit/http/interceptor.rs", &["pub struct AuditWsInterceptor; impl Interceptor for AuditWsInterceptor {}"], "`AuditWsInterceptor` says `Ws` and stands in no `ws/` => move it to `audit/ws/interceptor.rs`, or name it `AuditHttpInterceptor` — a name says the edge it stands in"),
        ("audit/interceptor.rs", &["pub struct AuditHttpInterceptor; impl Interceptor for AuditHttpInterceptor {}"], "`AuditHttpInterceptor` says `Http` and stands in no `http/` => move it to `audit/http/interceptor.rs`, or name it `AuditInterceptor` — a name says the edge it stands in"),
        ("sign_in/http/guard.rs", &["pub type SocialGuard = nest_rs::authn::AuthnGuard<Scheme>;"], "`SocialGuard` stands in `http/` and does not say so => name it `SocialHttpGuard` in `sign_in/http/guards/social.rs`, or `SignInHttpGuard` here — any edge may hold a guard, so its name says which"),
        ("sign_in/http/guard.rs", &["pub type SignInHttpGuard = nest_rs::authn::AuthnGuard<Scheme>;", "pub type SocialGuard = nest_rs::authn::AuthnGuard<Scheme>;"], "`SocialGuard` stands in `http/` and does not say so => name it `SocialHttpGuard` in `sign_in/http/guards/social.rs` — any edge may hold a guard, so its name says which"),
        ("authn/strategy.rs", &["pub type AuthnGuard = nest_rs::authn::AuthnGuard<Scheme>;", "pub type AuthnStrategy = nest_rs::authn::JwtStrategy<Scheme>;"], "`AuthnGuard` stands in `strategy.rs` => move it to `authn/guard.rs` — a name's last word is its file"),
        ("domain/exception_filter.rs", &["pub struct DomainErrorFilter; impl ExceptionFilter for DomainErrorFilter {}"], "`DomainErrorFilter` implements `ExceptionFilter` and does not end in `ExceptionFilter` => name it `DomainErrorExceptionFilter` — a name's last word is its file"),
        ("users/pipes/non_empty.rs", &["pub struct NonEmptyPipe; impl Pipe for NonEmptyPipe {}"], "`NonEmptyPipe` is an argument's or a field's pipe, which `Piped<…>` and `#[pipe(…)]` already say => name it `NonEmpty`"),
        ("sign_in/dtos/login_dto.rs", &["pub struct LoginDto;"], "`LoginDto` stands in `dtos/login_dto.rs` => move it to `sign_in/dtos/login.rs` — the folder says the rest"),
        ("sign_in/http/dto.rs", &["pub struct LoginDto;"], "`LoginDto` stands in `http/` => move it to `sign_in/dtos/login.rs` — a transfer object lives at the port"),
        ("users/dto.rs", &["pub struct PersonDto;"], "`PersonDto` does not open with `User`, its module's word => move it to `users/dtos/person.rs` — a word of its own takes a file of its own"),
        ("users/dto.rs", &["pub struct UsernameDto;"], "`UsernameDto` does not open with `User`, its module's word => move it to `users/dtos/username.rs` — a word of its own takes a file of its own"),
        ("users/dto.rs", &["pub struct UserDto;", "pub struct UsersPageDto;", "pub struct User2Dto;"], ""),
        ("auth/guard.rs", &["pub struct AuthorGuard; impl Guard for AuthorGuard {}"], "`AuthorGuard` does not open with `Auth`, its module's word => move it to `auth/guards/author.rs`, or name it `AuthGuard` — a word of its own takes a file of its own"),
        ("dev_token/dto.rs", &["pub struct DevtokenPageDto;"], ""),
        ("cats/http/controller.rs", &["#[controller] pub struct CatsController;", "#[controller] pub struct CatsuitsController;"], "`CatsuitsController` does not open with `Cats`, its module's word => name it `CatsCatsuitsController`, or move it to a module of its own, `catsuits/http/controller.rs` — a name's first word is its module"),
        ("cat/store.rs", &["pub struct CategoryStore;"], "`CategoryStore` does not open with `Cat`, its module's word => move it to `cat/category_store.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudiobookConfig;"], "`AudiobookConfig` ends in `Config` and carries no `#[config]` => name it `AudioAudiobook` — a struct nested in a config is vocabulary"),
        ("posts/store.rs", &["pub struct PublicationStore;"], "`PublicationStore` does not open with `Post`, its module's word => move it to `posts/publication_store.rs` — a word of its own takes a file of its own"),
        ("posts/service.rs", &["#[injectable] pub struct PostsService; impl Guard for PostsService {}"], ""),
        ("posts/service.rs", &["#[injectable] pub struct PostsService; #[listeners] impl PostsService {}"], ""),
        ("posts/service.rs", &["#[injectable] pub struct BillingService;"], "`BillingService` does not open with `Posts`, its module's word => move it to `posts/services/billing.rs`, or name it `PostsService` — a word of its own takes a file of its own"),
        ("posts/service.rs", &["#[injectable] pub struct UpcomingEventsService;"], "`UpcomingEventsService` does not open with `Posts`, its module's word => move it to `posts/services/upcoming_events.rs`, or name it `PostsService` — a word of its own takes a file of its own"),
        ("posts/service.rs", &["#[injectable] pub struct PostsHttpService;"], "`PostsHttpService` says more than its module => move it to `posts/services/posts_http.rs`, or name it `PostsService` — a word of its own takes a file of its own"),
        ("users/graphql/resolver.rs", &["#[resolver] pub struct UsersResolver;", "pub struct NameInput;"], "`NameInput` stands in `resolver.rs` => move it to `users/graphql/inputs/name.rs` — a name's last word is its file"),
        ("audit_queue/queue/processor.rs", &["pub struct AuditQueueProcessor; #[processor] impl AuditQueueProcessor {}"], ""),
        ("@apps/api/src/status/controller.rs", &["#[controller] pub struct StatusController;"], ""),
        ("@apps/api/src/status/controller.rs", &["#[controller] pub struct PingController;"], "`PingController` does not open with `Status`, its module's word => name it `StatusController`, or move it to a module of its own, `ping/controller.rs` — a name's first word is its module"),
        ("posts/mail.rs", &["#[mail] pub struct PostPublishedMail;"], ""),
        ("identity/mails/password_reset.rs", &["#[mail] pub struct PasswordResetMail;"], ""),
        ("identity/mail.rs", &["#[mail] pub struct PasswordResetMail;"], "`PasswordResetMail` does not open with `Identity`, its module's word => move it to `identity/mails/password_reset.rs` — a word of its own takes a file of its own"),
        ("posts/service.rs", &["#[injectable] pub struct PostsService;", "#[mail] pub struct PostPublishedMail;"], "`PostPublishedMail` stands in `service.rs` => move it to `posts/mail.rs` — a name's last word is its file"),
        ("posts/queue/mail.rs", &["#[mail] pub struct PostPublishedMail;"], "`PostPublishedMail` stands in `queue/` => move it to `posts/mail.rs` — a mail lives at the port"),
        ("posts/mail.rs", &["#[mail] pub struct PostPublished;"], "`PostPublished` carries `#[mail]` and does not end in `Mail` => name it `PostPublishedMail` — a name's last word is its file"),
        ("posts/mail.rs", &["#[mail] pub struct PostPublishedEmail;"], "`PostPublishedEmail` carries `#[mail]` and does not end in `Mail` => name it `PostPublishedMail` — a name's last word is its file"),
        ("identity/mails/password_reset_email.rs", &["#[mail] pub struct PasswordResetEmail;"], "`PasswordResetEmail` carries `#[mail]` and does not end in `Mail` => name it `PasswordResetMail` in `identity/mails/password_reset.rs` — a name's last word is its file"),
        ("posts/mail.rs", &["#[mail] pub struct Email;"], "`Email` carries `#[mail]` and does not end in `Mail` => name it `PostMail` — a name's last word is its file"),
        ("identity/mails/verify_email.rs", &["#[mail] pub struct VerifyEmailMail;"], ""),
        ("posts/mails/welcome_mail.rs", &["#[mail] pub struct WelcomeMail;"], "`WelcomeMail` stands in `mails/welcome_mail.rs` => move it to `posts/mails/welcome.rs` — the folder says the rest"),
        ("posts/mail.rs", &["pub struct Letter;"], "`mail.rs` declares `Letter`, and no type ending in `Mail` => name the file for what it declares, or the type for its role"),
        ("posts/services/input.rs", &["#[injectable] pub struct InputService;"], ""),
        ("posts/services/billing.rs", &["#[injectable] pub struct BillingService;"], ""),
        ("sign_in/services/oauth_client.rs", &["#[injectable] pub struct OAuthClientService;"], ""),
        ("audio/queue/processor.rs", &["#[injectable] pub struct AudioProcessor; #[scheduled] impl AudioProcessor {} #[processor] impl AudioProcessor {}"], ""),
        ("trim_strings/pipe.rs", &["pub struct TrimStringsPipe; impl Pipe for TrimStringsPipe {} impl GlobalPipe for TrimStringsPipe {}"], ""),
        ("trim_strings/pipe.rs", &["pub struct TrimStrings; impl GlobalPipe for TrimStrings {}"], "`TrimStrings` implements `GlobalPipe` and does not end in `Pipe` => name it `TrimStringsPipe` — a name's last word is its file"),
        ("users/pipes/slug.rs", &["pub struct SlugPipe; impl FieldPipe for SlugPipe {}"], "`SlugPipe` is an argument's or a field's pipe, which `Piped<…>` and `#[pipe(…)]` already say => name it `Slug`"),
        ("users/pipe.rs", &["pub struct NonEmpty; impl Pipe for NonEmpty {}"], "`NonEmpty` stands in `pipe.rs` => move it to `users/pipes/non_empty.rs` — an argument's or a field's pipe takes a file of its own in `pipes/`"),
        ("users/service.rs", &["#[injectable] pub struct UsersService;", "pub struct NonEmpty; impl Pipe for NonEmpty {}"], "`NonEmpty` stands in `service.rs` => move it to `users/pipes/non_empty.rs` — an argument's or a field's pipe takes a file of its own in `pipes/`"),
        ("posts/guard.rs", &["pub struct PostGuard; impl Guard for PostGuard {}", "#[cfg(test)] struct Deny; #[cfg(test)] impl Guard for Deny {}"], ""),
        ("posts/guard.rs", &["pub struct Guarded; impl Guard for Guarded {}"], "`Guarded` implements `Guard` and does not end in `Guard` => name it `GuardedGuard` in `posts/guards/guarded.rs`, or `PostGuard` here — a name's last word is its file"),
        ("posts/guard.rs", &["pub struct PrintQueue; impl Guard for PrintQueue {}"], "`PrintQueue` implements `Guard` and does not end in `Guard` => name it `PrintQueueGuard` in `posts/guards/print_queue.rs`, or `PostGuard` here — a name's last word is its file"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudioRetry;"], ""),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct RetryConfig;"], "`RetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetry` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudioRetryConfig;"], "`AudioRetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetry` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct QueueConfig;"], "`QueueConfig` ends in `Config` and carries no `#[config]` => name it `AudioQueueOptions` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudioHttpConfig;"], "`AudioHttpConfig` ends in `Config` and carries no `#[config]` => name it `AudioHttpOptions` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudioRetry;", "pub struct RetryConfig;"], "`RetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetryOptions` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub enum AudioRetry {}", "pub struct AudioRetryConfig;"], "`AudioRetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetryOptions` — a struct nested in a config is vocabulary"),
        ("posts/http/config.rs", &["#[config] pub struct PostsHttpConfig;", "pub struct HttpConfig;"], "`HttpConfig` ends in `Config` and carries no `#[config]` => name it `PostHttpOptions` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct QueueConfig;"], "`QueueConfig` says `Queue` and stands in no `queue/` => name it `AudioQueueConfig` in `audio/queue/config.rs`, or `AudioConfig` here — a name says the edge it stands in"),
        ("audio/config.rs", &["#[config] pub struct TranscodeConfig;"], "`TranscodeConfig` does not open with `Audio`, its module's word => name it `AudioConfig` — a name's first word is its module"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct TranscodeConfig;"], "`TranscodeConfig` does not open with `Audio`, its module's word => move it to `transcode/config.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct BinConfig;"], "`BinConfig` does not open with `Audio`, its module's word => name it `AudioBinConfig` in `audio_bin/config.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct GuardConfig;"], "`GuardConfig` does not open with `Audio`, its module's word => name it `AudioGuardConfig` in `audio_guard/config.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct InputConfig;"], "`InputConfig` does not open with `Audio`, its module's word => name it `AudioInputConfig` in `audio_input/config.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct OAuthConfig;"], "`OAuthConfig` does not open with `Audio`, its module's word => name it `AudioOAuthConfig` in `audio_oauth/config.rs` — a word of its own takes a file of its own"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct MatchConfig;"], "`MatchConfig` does not open with `Audio`, its module's word => name it `AudioMatchConfig` in `audio_match/config.rs` — a word of its own takes a file of its own"),
        ("upstream/indicator.rs", &["#[injectable] pub struct UpstreamIndicator;", "#[injectable] pub struct ErrorIndicator;"], "`ErrorIndicator` does not open with `Upstream`, its module's word => name it `UpstreamErrorIndicator` in `upstream_error/indicator.rs` — a word of its own takes a file of its own"),
        ("sign_in/http/controller.rs", &["#[controller] pub struct OAuthController;"], "`OAuthController` does not open with `SignIn`, its module's word => name it `SignInController` — a name's first word is its module"),
        ("sign_in/http/controller.rs", &["#[controller] pub struct OAuthClientController;"], "`OAuthClientController` does not open with `SignIn`, its module's word => name it `SignInController`, or move it to a module of its own, `oauth_client/http/controller.rs` — a name's first word is its module"),
        ("games/http/controller.rs", &["#[controller] pub struct MatchController;"], "`MatchController` does not open with `Games`, its module's word => name it `GamesController` — a name's first word is its module"),
        ("sign_in/service.rs", &["#[injectable] pub struct OAuthClientService;"], "`OAuthClientService` does not open with `SignIn`, its module's word => move it to `sign_in/services/oauth_client.rs`, or name it `SignInService` — a word of its own takes a file of its own"),
        ("sign_in/service.rs", &["#[injectable] pub struct HeroAuthorService;"], "`HeroAuthorService` does not open with `SignIn`, its module's word => move it to `sign_in/services/hero_author.rs`, or name it `SignInService` — a word of its own takes a file of its own"),
        ("billing/invoices/module.rs", &["#[module] pub struct BillingInvoicesModule;"], ""),
        ("billing/invoices/module.rs", &["#[module] pub struct InvoicesModule;"], ""),
        ("billing/invoices/module.rs", &["#[module] pub struct InvoiceModule;"], "`InvoiceModule` does not open with `BillingInvoices`, its module's word => name it `BillingInvoicesModule` — a name's first word is its module"),
        ("billing/invoices/module.rs", &["#[module] pub struct BillingModule;"], "`BillingModule` does not open with `BillingInvoices`, its module's word => name it `BillingInvoicesModule` — a name's first word is its module"),
        ("billing/invoices/http/controller.rs", &["#[controller] pub struct BillingInvoicesController;"], ""),
        ("billing/invoices/http/controller.rs", &["#[controller] pub struct InvoicesController;"], ""),
        ("billing/invoices/http/controller.rs", &["#[controller] pub struct BillingController;"], "`BillingController` does not open with `Invoices`, its module's word => move it to `billing/http/controller.rs`, or name it `InvoicesController` — a name's first word is its module"),
        ("upstream/indicator.rs", &["#[injectable] pub struct UpstreamIndicator;"], ""),
        ("upstream/indicator.rs", &["#[injectable] pub struct UpstreamIndicator; #[indicators] impl UpstreamIndicator {}"], ""),
        ("upstream/probe.rs", &["#[injectable] pub struct UpstreamProbe; #[indicators] impl UpstreamProbe {}"], "`UpstreamProbe` carries `#[indicators]` and does not end in `Indicator` => name it `UpstreamIndicator` in `upstream/indicator.rs` — a name's last word is its file"),
        ("upstream/service.rs", &["#[injectable] pub struct UpstreamService;", "#[injectable] pub struct UpstreamHealth; #[indicators] impl UpstreamHealth {}"], "`UpstreamHealth` carries `#[indicators]` and does not end in `Indicator` => name it `UpstreamIndicator` in `upstream/indicator.rs` — a name's last word is its file"),
        ("upstream/service.rs", &["#[injectable] pub struct UpstreamService; #[indicators] impl UpstreamService {}"], ""),
        ("upstream/indicator.rs", &["#[injectable] pub struct SearchIndicator;"], "`SearchIndicator` does not open with `Upstream`, its module's word => name it `UpstreamIndicator` — a name's first word is its module"),
        ("upstream/health/indicator.rs", &["#[injectable] pub struct UpstreamIndicator;"], "`UpstreamIndicator` does not open with `Health`, its module's word => move it to `upstream/indicator.rs`, or name it `HealthIndicator` — a name's first word is its module"),
        ("posts/events/listener.rs", &["#[injectable] pub struct PostsListener; #[listeners] impl PostsListener {}", "pub struct PostDeletedEvent;"], "`PostDeletedEvent` stands in `listener.rs` => move it to `posts/event.rs` — a name's last word is its file"),
        ("posts/event.rs", &["pub struct PostPublishedEvent;"], ""),
        ("posts/event.rs", &["pub struct OrderPlacedEvent;"], "`OrderPlacedEvent` does not open with `Post`, its module's word => move it to `posts/order_placed_event.rs` — a word of its own takes a file of its own"),
        ("posts/post_deleted_event.rs", &["pub struct PostDeletedEvent;"], ""),
        ("posts/services/upcoming_events.rs", &["#[injectable] pub struct UpcomingEventsService;"], ""),
        ("posts/guards/print_queue.rs", &["pub struct PrintQueueGuard; impl Guard for PrintQueueGuard {}"], ""),
        ("posts/http/service.rs", &["#[injectable] pub struct PostsHttpService;"], ""),
        ("posts/http/service.rs", &["#[injectable] pub struct PostsService;"], "`PostsService` stands in `http/` and does not say so => name it `PostsHttpService` — any edge may hold a service, so its name says which"),
        ("posts/http/controllers/admin.rs", &["#[controller] pub struct AdminController;"], "`AdminController` stands in `controllers/admin.rs` => name it `PostsController` in `posts/http/controller.rs`, or move it to a module of its own, `admin/http/controller.rs` — a name's last word is its file"),
        ("billing/http/invoices/controller.rs", &["#[controller] pub struct InvoicesController;"], "`InvoicesController` stands in `invoices/controller.rs` => name it `BillingController` in `billing/http/controller.rs`, or move it to a module of its own, `invoices/http/controller.rs` — a name's last word is its file"),
        ("posts/http/interceptors/tracing.rs", &["pub struct TracingHttpInterceptor; impl Interceptor for TracingHttpInterceptor {}"], ""),
        ("billing/invoices/service.rs", &["#[injectable] pub struct BillingService;"], "`BillingService` does not open with `Invoices`, its module's word => move it to `billing/service.rs`, or name it `InvoicesService` — a name's first word is its module"),
        ("upstream/health/module.rs", &["#[module] pub struct UpstreamHealthModule;"], ""),
        ("posts/error.rs", &["pub enum PostError {}"], ""),
        ("posts/error.rs", &["pub enum PostFailure {}"], "`error.rs` declares `PostFailure`, and no type ending in `Error` => name the file for what it declares, or the type for its role"),
        ("posts/client.rs", &["pub fn connect() {}", "pub struct Session;"], ""),
        ("posts/client.rs", &["pub struct Session;"], "`client.rs` declares `Session`, and no type ending in `Client` => name the file for what it declares, or the type for its role"),
        ("posts/dto.rs", &["pub struct Posting;"], "`dto.rs` declares `Posting`, and no type ending in `Dto` => name the file for what it declares, or the type for its role"),
        ("posts/mod.rs", &["pub struct Posting;"], ""),
        ("posts/mod.rs", &["#[injectable] pub struct PostsService;"], "`PostsService` stands in `mod.rs` => move it to `posts/service.rs` — a name's last word is its file"),
        ("posts/http/module.rs", &["#[module] pub struct PostsModule;"], "`PostsModule` stands in `http/` and does not say so => name it `PostsHttpModule` — any edge may hold a module, so its name says which"),
        ("posts/http/client.rs", &["pub struct PostClient;"], "`PostClient` stands in `http/` and does not say so => name it `PostHttpClient` — any edge may hold a client, so its name says which"),
        ("posts/http/store.rs", &["pub struct PublicationStore;"], "`PublicationStore` does not open with `Post`, its module's word => move it to `posts/http/publication_store.rs` — a word of its own takes a file of its own"),
        ("posts/http/client.rs", &["pub struct HttpClient;"], "`HttpClient` does not open with `Post`, its module's word => name it `PostHttpClient` — a name's first word is its module"),
        ("posts/http/store.rs", &["pub struct HttpStore;"], "`HttpStore` does not open with `Post`, its module's word => name it `PostHttpStore` — a name's first word is its module"),
        ("posts/http/registry.rs", &["pub struct HttpRegistry;"], "`HttpRegistry` does not open with `Post`, its module's word => name it `PostHttpRegistry` — a name's first word is its module"),
        ("posts/http/factory.rs", &["pub struct HttpFactory;"], "`HttpFactory` does not open with `Post`, its module's word => name it `PostHttpFactory` — a name's first word is its module"),
        ("posts/http/source.rs", &["pub struct HttpSource;"], "`HttpSource` does not open with `Post`, its module's word => name it `PostHttpSource` — a name's first word is its module"),
        ("posts/http/bridge.rs", &["pub struct HttpBridge;"], "`HttpBridge` does not open with `Post`, its module's word => name it `PostHttpBridge` — a name's first word is its module"),
        ("posts/http/client.rs", &["pub struct HttpV2Client;"], "`HttpV2Client` does not open with `Post`, its module's word => name it `PostHttpV2Client` — a name's first word is its module"),
        ("posts/guards/api_key_guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` stands in `guards/api_key_guard.rs` => move it to `posts/guards/api_key.rs` — the folder says the rest"),
        ("posts/http/guards/social.rs", &["pub struct SocialHttpGuard; impl Guard for SocialHttpGuard {}"], ""),
        ("posts/http/guards/social_http.rs", &["pub struct SocialHttpGuard; impl Guard for SocialHttpGuard {}"], "`SocialHttpGuard` stands in `guards/social_http.rs` => move it to `posts/http/guards/social.rs` — the folder says the rest"),
        ("posts/http/services/upload_http.rs", &["#[injectable] pub struct UploadHttpService;"], "`UploadHttpService` stands in `services/upload_http.rs` => move it to `posts/http/services/upload.rs` — the folder says the rest"),
        ("posts/http/guards/print_queue.rs", &["pub struct PrintQueueGuard; impl Guard for PrintQueueGuard {}"], "`PrintQueueGuard` stands in `http/` and does not say so => name it `PrintQueueHttpGuard` — any edge may hold a guard, so its name says which"),
        ("@apps/api/src/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], ""),
        ("@apps/api/src/config.rs", &["#[config] pub struct RelayConfig;"], ""),
        ("@apps/my-api/src/module.rs", &["#[module] pub struct MyApiModule;"], ""),
        ("@apps/api/src/status/http/controller.rs", &["#[controller] pub struct StatusController;"], ""),
        ("@crates/nestrs-foo/src/input.rs", &["pub struct FooInput;"], ""),
        ("@crates/nestrs-foo/src/interceptor.rs", &["pub struct FooHttpInterceptor; impl Interceptor for FooHttpInterceptor {}"], ""),
        ("@crates/nestrs-foo/src/http/interceptor.rs", &["pub struct FooInterceptor; impl Interceptor for FooInterceptor {}"], "`FooInterceptor` stands in `http/` and does not say so => name it `FooHttpInterceptor` — any edge may hold an interceptor, so its name says which"),
        ("@crates/nestrs-foo/src/controller.rs", &["#[controller] pub struct FooController;"], ""),
        ("@crates/nestrs-foo/src/queue/module.rs", &["#[module] pub struct FooQueueModule;"], ""),
        ("@crates/nestrs-foo/src/ws/controller.rs", &["#[controller] pub struct FooController;"], "`FooController` stands in `ws/` => move it to `http/controller.rs` — a controller is the `http` edge's alone"),
        ("audit_queue/queue/module.rs", &["#[module] pub struct AuditQueueQueueModule;"], ""),
        ("audit_queue/queue/module.rs", &["#[module] pub struct AuditQueueModule;"], "`AuditQueueModule` stands in `queue/` and does not say so => name it `AuditQueueQueueModule` — any edge may hold a module, so its name says which"),
        ("audit_queue/queue/guard.rs", &["pub struct AuditQueueGuard; impl Guard for AuditQueueGuard {}"], "`AuditQueueGuard` stands in `queue/` and does not say so => name it `AuditQueueQueueGuard` — any edge may hold a guard, so its name says which"),
        ("audit_queue/guard.rs", &["pub struct AuditQueueGuard; impl Guard for AuditQueueGuard {}"], ""),
        ("print_queues/guard.rs", &["pub struct PrintQueueGuard; impl Guard for PrintQueueGuard {}"], ""),
        ("sign_in/exception_filter.rs", &["pub struct SignInGraphql; impl ExceptionFilter for SignInGraphql {}"], "`SignInGraphql` implements `ExceptionFilter` and does not end in `ExceptionFilter` => name it `SignInGraphqlExceptionFilter` in `sign_in/graphql/exception_filter.rs`, or `SignInExceptionFilter` here — a name's last word is its file"),
        ("posts/tests/guard.rs", &["pub struct Deny; impl Guard for Deny {}"], ""),
        ("@crates/nestrs-print-queue/src/queue/processor.rs", &["pub struct PrintQueueProcessor; #[processor] impl PrintQueueProcessor {}"], ""),
        ("@crates/nestrs-foo/src/queue/processor.rs", &["pub struct FooQueueProcessor; #[processor] impl FooQueueProcessor {}"], "`FooQueueProcessor` says its edge twice => name it `FooProcessor` — a processor is the `queue` edge's alone"),
        ("@crates/nestrs-foo/src/http/service.rs", &["#[injectable] pub struct FooService;"], "`FooService` stands in `http/` and does not say so => name it `FooHttpService` — any edge may hold a service, so its name says which"),
        ("statuses/service.rs", &["#[injectable] pub struct StatusService;"], "`StatusService` does not open with `Statuses`, its module's word => move it to `statuses/services/status.rs`, or name it `StatusesService` — a word of its own takes a file of its own"),
        ("posts/pipes/slug.rs", &["pub struct Slug;", "pub struct SlugPipe; impl Pipe for SlugPipe {}"], "`SlugPipe` is an argument's or a field's pipe, which `Piped<…>` and `#[pipe(…)]` already say => name it `Slug`, a name another type of this file takes: merge the two, or tell them apart"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct PostsHttpController;"], "`PostsHttpController` says its edge twice => name it `PostsController`, a name another type of this file takes: merge the two, or tell them apart — a controller is the `http` edge's alone"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct HttpController;"], "`HttpController` says its edge twice => name it `PostsController`, a name another type of this file takes: merge the two, or tell them apart — a controller is the `http` edge's alone"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct Controller;"], "`Controller` does not open with `Posts`, its module's word => name it `PostsController`, a name another type of this file takes: merge the two, or tell them apart — a name's first word is its module"),
        ("posts/http/controller.rs", &["#[controller] pub struct PostsController;", "#[controller] pub struct PostsAdminController;", "#[controller] pub struct AdminController;"], "`AdminController` does not open with `Posts`, its module's word => move it to `admin/http/controller.rs` — a word of its own takes a file of its own"),
        ("@crates/nestrs-foo/src/queue/processor.rs", &["pub struct FooProcessor; #[processor] impl FooProcessor {}", "pub struct FooQueueProcessor; #[processor] impl FooQueueProcessor {}"], "`FooQueueProcessor` says its edge twice => name it `FooProcessor`, a name another type of this file takes: merge the two, or tell them apart — a processor is the `queue` edge's alone"),
        ("audit/http/interceptor.rs", &["pub struct AuditHttpInterceptor; impl Interceptor for AuditHttpInterceptor {}", "pub struct AuditInterceptor; impl Interceptor for AuditInterceptor {}"], "`AuditInterceptor` stands in `http/` and does not say so => name it `AuditHttpInterceptor`, a name another type of this file takes: merge the two, or tell them apart — any edge may hold an interceptor, so its name says which"),
        ("posts/http/module.rs", &["#[module] pub struct PostsHttpModule;", "#[module] pub struct PostsModule;"], "`PostsModule` stands in `http/` and does not say so => name it `PostsHttpModule`, a name another type of this file takes: merge the two, or tell them apart — any edge may hold a module, so its name says which"),
        ("posts/http/module.rs", &["#[module] pub struct PostsHttpModule;", "#[module] pub struct HttpModule;"], "`HttpModule` does not open with `Posts`, its module's word => name it `PostsHttpModule`, a name another type of this file takes: merge the two, or tell them apart — a name's first word is its module"),
        ("posts/http/service.rs", &["#[injectable] pub struct PostsHttpService;", "#[injectable] pub struct PostsService;"], "`PostsService` stands in `http/` and does not say so => name it `PostsHttpService`, a name another type of this file takes: merge the two, or tell them apart — any edge may hold a service, so its name says which"),
        ("posts/http/client.rs", &["pub struct PostHttpClient;", "pub struct PostClient;"], "`PostClient` stands in `http/` and does not say so => name it `PostHttpClient`, a name another type of this file takes: merge the two, or tell them apart — any edge may hold a client, so its name says which"),
        ("posts/guard.rs", &["pub struct PostGuard; impl Guard for PostGuard {}", "pub struct Post; impl Guard for Post {}"], "`Post` implements `Guard` and does not end in `Guard` => name it `PostGuard`, a name another type of this file takes: merge the two, or tell them apart — a name's last word is its file"),
        ("posts/guard.rs", &["pub struct FenceGuard;", "pub struct Fence; impl Guard for Fence {}"], "`FenceGuard` does not open with `Post`, its module's word => move it to `posts/guards/fence.rs` — a word of its own takes a file of its own\n`Fence` implements `Guard` and does not end in `Guard` => name it `PostGuard` — a name's last word is its file"),
        ("@crates/nestrs-foo/src/interceptor.rs", &["pub struct FooInterceptor; impl Interceptor for FooInterceptor {}", "pub struct Foo; impl Interceptor for Foo {}"], "`Foo` implements `Interceptor` and does not end in `Interceptor` => name it `FooInterceptor`, a name another type of this file takes: merge the two, or tell them apart — a name's last word is its file"),
        ("status/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Status`, its module's word => move it to `status/guards/api_key.rs`, or name it `StatusGuard` — a word of its own takes a file of its own"),
        ("analytics/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Analytics`, its module's word => move it to `analytics/guards/api_key.rs`, or name it `AnalyticsGuard` — a word of its own takes a file of its own"),
        ("sms/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Sms`, its module's word => move it to `sms/guards/api_key.rs`, or name it `SmsGuard` — a word of its own takes a file of its own"),
        ("news/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `News`, its module's word => move it to `news/guards/api_key.rs`, or name it `NewsGuard` — a word of its own takes a file of its own"),
        ("canvas/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Canvas`, its module's word => move it to `canvas/guards/api_key.rs`, or name it `CanvasGuard` — a word of its own takes a file of its own"),
        ("redis/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Redis`, its module's word => move it to `redis/guards/api_key.rs`, or name it `RedisGuard` — a word of its own takes a file of its own"),
        ("series/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Series`, its module's word => move it to `series/guards/api_key.rs`, or name it `SeriesGuard` — a word of its own takes a file of its own"),
        ("courses/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Courses`, its module's word => move it to `courses/guards/api_key.rs`, or name it `CoursesGuard` — a word of its own takes a file of its own"),
        ("order_status/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `OrderStatus`, its module's word => move it to `order_status/guards/api_key.rs`, or name it `OrderStatusGuard` — a word of its own takes a file of its own"),
        ("address/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Address`, its module's word => move it to `address/guards/api_key.rs`, or name it `AddressGuard` — a word of its own takes a file of its own"),
        ("categories/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Category`, its module's word => move it to `categories/guards/api_key.rs`, or name it `CategoryGuard` — a word of its own takes a file of its own"),
        ("boxes/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Box`, its module's word => move it to `boxes/guards/api_key.rs`, or name it `BoxGuard` — a word of its own takes a file of its own"),
        ("order_items/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `OrderItem`, its module's word => move it to `order_items/guards/api_key.rs`, or name it `OrderItemGuard` — a word of its own takes a file of its own"),
        ("status/event.rs", &["pub struct StatuChangedEvent;"], ""),
        ("status/config.rs", &["#[config] pub struct StatusConfig;", "pub struct RetryConfig;"], "`RetryConfig` ends in `Config` and carries no `#[config]` => name it `StatusRetry` — a struct nested in a config is vocabulary"),
        ("api_v2/http/controller.rs", &["#[controller] pub struct ApiV2Controller;"], ""),
        ("api_v2/http/controller.rs", &["#[controller] pub struct ApiV2HttpController;"], "`ApiV2HttpController` says its edge twice => name it `ApiV2Controller` — a controller is the `http` edge's alone"),
        ("api_v2/http/controller.rs", &["#[controller] pub struct ApiV3Controller;"], "`ApiV3Controller` does not open with `ApiV2`, its module's word => name it `ApiV2V3Controller`, or move it to a module of its own, `api/http/controller.rs` — a name's first word is its module"),
        ("posts/v2/http/controller.rs", &["#[controller] pub struct PostsV2Controller;"], ""),
        ("posts/v2/http/controller.rs", &["#[controller] pub struct V2Controller;"], ""),
        ("posts_v2/comments/http/controller.rs", &["#[controller] pub struct PostsV2Controller;"], "`PostsV2Controller` does not open with `Comments`, its module's word => move it to `posts_v2/http/controller.rs`, or name it `CommentsController` — a name's first word is its module"),
        ("print_queue_v2/module.rs", &["#[module] pub struct PrintQueueV2Module;"], ""),
        ("print_queue_v2/guard.rs", &["pub struct PrintQueueV2Guard; impl Guard for PrintQueueV2Guard {}"], ""),
        ("print_queue_v2/queue/processor.rs", &["pub struct PrintQueueV2Processor; #[processor] impl PrintQueueV2Processor {}"], ""),
        ("print_queue_v2/queue/module.rs", &["#[module] pub struct PrintQueueV2QueueModule;"], ""),
        ("print_queue_v2/queue/module.rs", &["#[module] pub struct PrintQueueV2Module;"], "`PrintQueueV2Module` stands in `queue/` and does not say so => name it `PrintQueueV2QueueModule` — any edge may hold a module, so its name says which"),
        ("print_queue/http/guard.rs", &["pub struct PrintQueueV2HttpGuard; impl Guard for PrintQueueV2HttpGuard {}"], ""),
        ("posts/queue/processor.rs", &["pub struct AuditProcessor; #[processor] impl AuditProcessor {}", "pub struct PostsProcessor; #[processor] impl PostsProcessor {}"], "`AuditProcessor` does not open with `Posts`, its module's word => name it `PostsAuditProcessor`, or move it to a module of its own, `audit/queue/processor.rs` — a name's first word is its module"),
        ("posts/mcp/tool.rs", &["#[mcp] pub struct PostsSearchTools;", "#[mcp] pub struct PostsWriteTools;"], "`PostsSearchTools` carries `#[mcp]` and does not end in `Tool` => name it `PostsSearchTool` — a name's last word is its file\n`PostsWriteTools` carries `#[mcp]` and does not end in `Tool` => name it `PostsWriteTool` — a name's last word is its file"),
        ("posts/http/controller.rs", &["#[controller] pub struct ReadApi;", "#[controller] pub struct WriteApi;"], "`ReadApi` carries `#[controller]` and does not end in `Controller` => name it `PostsController` — a name's last word is its file\n`WriteApi` carries `#[controller]` and does not end in `Controller` => name it `PostsWriteApiController` — a name's last word is its file"),
        ("posts/http/controller.rs", &["#[controller] pub struct AdminController;", "#[controller] pub struct BillingController;"], "`AdminController` does not open with `Posts`, its module's word => name it `PostsController`, or move it to a module of its own, `admin/http/controller.rs` — a name's first word is its module\n`BillingController` does not open with `Posts`, its module's word => name it `PostsBillingController`, or move it to a module of its own, `billing/http/controller.rs` — a name's first word is its module"),
        ("posts/schedule/tasks.rs", &["#[injectable] pub struct PostsTasks; #[scheduled] impl PostsTasks {}", "#[injectable] pub struct PostsNightlyTask; #[scheduled] impl PostsNightlyTask {}"], "`PostsNightlyTask` carries `#[scheduled]` and does not end in `Tasks` => name it `PostsNightlyTasks` — a name's last word is its file"),
        ("posts/guard.rs", &["pub struct Fence; impl Guard for Fence {}", "pub struct Moat; impl Guard for Moat {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here — a name's last word is its file\n`Moat` implements `Guard` and does not end in `Guard` => name it `MoatGuard` in `posts/guards/moat.rs` — a name's last word is its file"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct RetryConfig;", "pub struct AudioRetryConfig;"], "`RetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetry` — a struct nested in a config is vocabulary\n`AudioRetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetryOptions` — a struct nested in a config is vocabulary"),
        ("courses/dto.rs", &["pub struct CourseDto;"], ""),
        ("courses/guard.rs", &["pub struct CourseGuard; impl Guard for CourseGuard {}"], ""),
        ("courses/store.rs", &["pub struct CourseStore;"], ""),
        ("courses/event.rs", &["pub struct CourseChangedEvent;"], ""),
        ("releases/dto.rs", &["pub struct ReleaseDto;"], ""),
        ("caches/store.rs", &["pub struct CacheStore;"], ""),
        ("movies/guard.rs", &["pub struct MovieGuard; impl Guard for MovieGuard {}"], ""),
        ("heroes/dto.rs", &["pub struct HeroDto;"], ""),
        ("shelves/dto.rs", &["pub struct ShelfDto;"], ""),
        ("sales_people/dto.rs", &["pub struct SalesPersonDto;"], ""),
        ("school/courses/dto.rs", &["pub struct SchoolCourseDto;"], ""),
        ("movies/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Movies`, its module's word => move it to `movies/guards/api_key.rs`, or name it `MoviesGuard` — a word of its own takes a file of its own"),
        ("heroes/guard.rs", &["pub struct ApiKeyGuard; impl Guard for ApiKeyGuard {}"], "`ApiKeyGuard` does not open with `Heroes`, its module's word => move it to `heroes/guards/api_key.rs`, or name it `HeroesGuard` — a word of its own takes a file of its own"),
        ("courses/http/controller.rs", &["#[controller] pub struct CourseController;"], "`CourseController` does not open with `Courses`, its module's word => name it `CoursesController` — a name's first word is its module"),
        ("posts/http/config.rs", &["#[config] pub struct PostsHttpConfig;", "pub struct RetryHttpConfig;", "pub struct RetryConfig;"], "`RetryHttpConfig` ends in `Config` and carries no `#[config]` => name it `PostRetryHttpOptions` — a struct nested in a config is vocabulary\n`RetryConfig` ends in `Config` and carries no `#[config]` => name it `PostRetry` — a struct nested in a config is vocabulary"),
        ("posts/http/config.rs", &["#[config] pub struct PostsHttpConfig;", "pub struct HttpV2Config;"], "`HttpV2Config` ends in `Config` and carries no `#[config]` => name it `PostHttpV2Options` — a struct nested in a config is vocabulary"),
        ("billing/invoices/config.rs", &["#[config] pub struct BillingInvoicesConfig;", "pub struct InvoiceRetryConfig;"], "`InvoiceRetryConfig` ends in `Config` and carries no `#[config]` => name it `InvoiceRetry` — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "pub struct AudioRetry;", "pub struct AudioRetryOptions;", "pub struct RetryConfig;"], "`RetryConfig` ends in `Config` and carries no `#[config]` => name it `AudioRetryOptions`, a name another type of this file takes: merge the two, or tell them apart — a struct nested in a config is vocabulary"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct LibConfig;"], "`LibConfig` does not open with `Audio`, its module's word => name it `AudioLibConfig` in `audio_lib/config.rs` — a word of its own takes a file of its own"),
        ("@apps/api/src/status/controller.rs", &["#[controller] pub struct MainController;"], "`MainController` does not open with `Status`, its module's word => name it `StatusController` — a name's first word is its module"),
        ("@crates/nestrs-foo/src/controller.rs", &["#[controller] pub struct Controller;", "#[controller] pub struct HttpController;"], "`HttpController` says its edge twice => name it `Controller`, a name another type of this file takes: merge the two, or tell them apart — a controller is the `http` edge's alone"),
        ("@crates/nestrs-foo/src/http/controller.rs", &["#[controller] pub struct Controller;", "#[controller] pub struct HttpController;"], "`HttpController` says its edge twice => name it `Controller`, a name another type of this file takes: merge the two, or tell them apart — a controller is the `http` edge's alone"),
        ("audio/config.rs", &["#[config] pub struct AudioConfig;", "#[config] pub struct AudioBinConfig;", "#[config] pub struct BinConfig;"], "`AudioBinConfig` says more than its module => move it to `audio_bin/config.rs` — a word of its own takes a file of its own\n`BinConfig` does not open with `Audio`, its module's word => name it `AudioBinConfig` in `audio_bin/config.rs`, a name another type of this file takes: merge the two, or tell them apart — a word of its own takes a file of its own"),
    ];

    /// Read with the imports each writes alone.
    #[rustfmt::skip]
    const IMPORTED: &[Row] = &[
        ("posts/guard.rs", &["use crate::rails::Guard;", "pub struct Fence; impl Guard for Fence {}", "pub struct PostAuthorGuard;"], ""),
        ("posts/rails.rs", &["use nest_rs::core::*;", "pub trait Guard {}", "pub struct Rails; impl Guard for Rails {}"], ""),
        ("posts/guard.rs", &["use nest_rs::guards::Guard as Fw;", "pub struct Fence; impl Fw for Fence {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here — a name's last word is its file"),
        ("posts/guard.rs", &["use nest_rs::guards;", "pub struct Fence; impl guards::Guard for Fence {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here — a name's last word is its file"),
        ("posts/guard.rs", &["use nest_rs::guards::Guard;", "use crate::authors::PostGuard;", "pub struct Fence; impl Guard for Fence {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here, the file's import of that name written in full at each use (`crate::authors::PostGuard`) — a name's last word is its file"),
        ("posts/guard.rs", &["use nest_rs::guards::Guard;", "use crate::r#match::PostGuard;", "pub struct Fence; impl Guard for Fence {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here, the file's import of that name written in full at each use (`crate::r#match::PostGuard`) — a name's last word is its file"),
        ("posts/guard.rs", &["use nest_rs::guards::Guard;", "use crate::authors::FenceGuard;", "pub struct Fence; impl Guard for Fence {}"], "`Fence` implements `Guard` and does not end in `Guard` => name it `FenceGuard` in `posts/guards/fence.rs`, or `PostGuard` here — a name's last word is its file"),
        ("authn/module.rs", &["use nest_rs::core::module;", "use nest_rs::authn::AuthnModule;", "#[module] pub struct AuthModule;"], "`AuthModule` does not open with `Authn`, its module's word => name it `AuthnModule`, the file's import of that name written in full at each use (`nest_rs::authn::AuthnModule`) — a name's first word is its module"),
        ("@apps/hello/src/module.rs", &["use nest_rs::core::module;", "use features::hello::HelloModule;", "#[module] pub struct AppModule;"], "`AppModule` does not open with `Hello`, its module's word => name it `HelloModule`, the file's import of that name written in full at each use (`features::hello::HelloModule`) — a name's first word is its module"),
        ("posts/http/controller.rs", &["use nest_rs::http::controller;", "use crate::feeds::PostsController;", "#[controller] pub struct AdminController;"], "`AdminController` does not open with `Posts`, its module's word => name it `PostsController`, the file's import of that name written in full at each use (`crate::feeds::PostsController`), or move it to a module of its own, `admin/http/controller.rs` — a name's first word is its module"),
        ("posts/http/controller.rs", &["use nest_rs::http::controller;", "use crate::feeds::PostsController;", "#[controller] pub struct PostsAdminController;"], "`PostsAdminController` says more than its module and stands alone in its file => name it `PostsController`, the file's import of that name written in full at each use (`crate::feeds::PostsController`), or move it to a module of its own, `posts_admin/http/controller.rs` — a name holds what it takes, and nothing more"),
    ];

    /// Each row's file and its chunks, the framework's glob first where the row
    /// writes no import of its own, and what is refused of it.
    fn rows() -> impl Iterator<Item = (String, Vec<String>, &'static str)> {
        let glob = ROWS.iter().map(|row| (row, Some("use nest_rs::core::*;")));
        let own = IMPORTED.iter().map(|row| (row, None));
        glob.chain(own).map(|((path, chunks, refused), glob)| {
            let path = match path.strip_prefix('@') {
                Some(from_the_root) => from_the_root.to_owned(),
                None => format!("crates/features/src/{path}"),
            };
            let chunks = glob.iter().chain(chunks.iter());
            (
                path,
                chunks.map(|chunk| (*chunk).to_owned()).collect(),
                *refused,
            )
        })
    }

    /// The root manifest that makes `apps/` and `crates/features/` a nestrs workspace's.
    const WORKSPACE: &str = "[workspace]\nmembers = [\"crates/*\", \"apps/*\"]\n";

    fn scan_tree(files: &BTreeMap<String, Vec<String>>) -> Scan {
        let dir = tempfile::tempdir().unwrap();
        for (path, chunks) in files {
            write(dir.path(), &[(path, &chunks.join("\n"))]);
        }
        write(dir.path(), &[("Cargo.toml", WORKSPACE)]);
        let scan = scan(dir.path()).unwrap();
        assert!(scan.unparsable.is_empty(), "{:?}", scan.unparsable);
        scan
    }

    #[test]
    fn a_name_that_does_not_lead_to_its_file_is_refused_with_the_one_that_does() {
        let mut wrong = Vec::new();
        for (path, chunks, refused) in rows() {
            let scan = scan_tree(&BTreeMap::from([(path.clone(), chunks.clone())]));
            let said: Vec<String> = scan
                .findings
                .iter()
                .map(|finding| {
                    let printed = finding.to_string();
                    let (file, said) = printed.split_once("\n    ").unwrap();
                    assert_eq!(file, path);
                    said.replace("\n    ", " => ")
                })
                .collect();
            if said.join("\n") != refused {
                wrong.push(format!(
                    "{path} {chunks:?}\n  said    {said:#?}\n  expected {refused}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A name another type of the file declares, or an earlier refusal gave, is said to be
    /// held, and one the file imports is given with the path to write in its place.
    #[test]
    fn a_remedy_says_what_holds_the_name_it_gives() {
        for (path, chunks, _) in rows() {
            let (_, below) = path.split_once("/src/").unwrap();
            let imported: BTreeMap<&str, &str> =
                chunks.iter().filter_map(|chunk| binds(chunk)).collect();
            let mut given: Vec<String> = chunks
                .iter()
                .filter_map(|chunk| declares(chunk))
                .map(str::to_owned)
                .collect();
            let (mut firsts, mut seconds) = (Vec::new(), Vec::new());
            for finding in scan_tree(&BTreeMap::from([(path.clone(), chunks.clone())])).findings {
                let Breach::Name {
                    name, home, second, ..
                } = finding.breach
                else {
                    continue;
                };
                seconds.extend(second.map(|second| (name.clone(), second.home, true)));
                firsts.push((name, home, false));
            }
            for (name, home, is_second) in firsts.into_iter().chain(seconds) {
                if home.name == name {
                    continue;
                }
                let held = given.contains(&home.name);
                assert!(
                    !(held && is_second),
                    "{path} {chunks:?}: `{name}`, {home:?}"
                );
                let expected = if held {
                    Some(Holder::Type)
                } else {
                    imported
                        .get(home.name.as_str())
                        .filter(|_| home.path == below)
                        .map(|import| Holder::Import((*import).to_owned()))
                };
                assert_eq!(home.holder, expected, "{path} {chunks:?}: `{name}`");
                given.push(home.name);
            }
        }
    }

    /// The import a remedy writes at each use is one the lint passes there: as the file spells
    /// it, or from the crate's root where that climbs two levels or more.
    #[test]
    fn a_remedy_writes_an_import_in_full_as_the_lint_takes_it() {
        for (import, written) in [
            (
                "super::super::feeds::PostsController",
                "crate::posts::feeds::PostsController",
            ),
            (
                "super::{super::r#match::PostsController, module}",
                "crate::posts::r#match::PostsController",
            ),
            (
                "self::super::super::feeds::PostsController",
                "crate::posts::feeds::PostsController",
            ),
            (
                "super::super::super::PostsController",
                "crate::PostsController",
            ),
            ("super::PostsController", "super::PostsController"),
            (
                "crate::feeds::PostsController",
                "crate::feeds::PostsController",
            ),
            (
                "super::super::super::super::PostsController",
                "super::super::super::super::PostsController",
            ),
        ] {
            let scan = scan_tree(&BTreeMap::from([(
                "crates/features/src/posts/http/controller.rs".to_owned(),
                vec![
                    "use nest_rs::http::controller;".to_owned(),
                    format!("use {import};"),
                    "#[controller]\npub struct AdminController;".to_owned(),
                ],
            )]));
            let Breach::Name { home, .. } = &scan.findings[0].breach else {
                panic!("{import}: {:?}", scan.findings);
            };
            assert_eq!(
                home.holder,
                Some(Holder::Import(written.to_owned())),
                "{import}"
            );
        }

        // Its file is the module a `#[path]` makes of it.
        let scan = scan_tree(&BTreeMap::from([
            (
                "crates/features/src/feeds/mod.rs".to_owned(),
                vec!["#[path = \"../posts/http/controller.rs\"]\nmod controller;".to_owned()],
            ),
            (
                "crates/features/src/posts/http/controller.rs".to_owned(),
                vec![
                    "use nest_rs::http::controller;".to_owned(),
                    "use super::super::orders::PostsController;".to_owned(),
                    "#[controller]\npub struct AdminController;".to_owned(),
                ],
            ),
        ]));
        let holders: Vec<&Holder> = scan
            .findings
            .iter()
            .filter_map(|finding| match &finding.breach {
                Breach::Name { home, .. } => home.holder.as_ref(),
                _ => None,
            })
            .collect();
        let written = Holder::Import("crate::orders::PostsController".to_owned());
        assert_eq!(holders, [&written]);
    }

    /// The name a `use` chunk binds and the path it stands for, a glob's aside.
    fn binds(chunk: &str) -> Option<(&str, &str)> {
        let path = chunk.strip_prefix("use ")?.strip_suffix(';')?;
        let (path, name) = match path.split_once(" as ") {
            Some(renamed) => renamed,
            None => (path, path.rsplit("::").next()?),
        };
        (name != "*").then_some((name, path))
    }

    fn is_word(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    /// The type a chunk declares, `None` for an import or a function.
    fn declares(chunk: &str) -> Option<&str> {
        let mut words = chunk.split(|c| !is_word(c)).filter(|word| !word.is_empty());
        words.find(|word| ["struct", "enum", "trait", "type"].contains(word))?;
        words.next()
    }

    /// `chunk` with its type renamed, a path's segment of the same name left.
    fn renamed(chunk: &str, from: &str, to: &str) -> String {
        let mut out = String::new();
        for piece in chunk.split_inclusive(|c| !is_word(c)) {
            let word = piece.trim_end_matches(|c| !is_word(c));
            let written = if word == from && !out.ends_with("::") {
                to
            } else {
                word
            };
            out.push_str(written);
            out.push_str(&piece[word.len()..]);
        }
        out
    }

    /// Take every first remedy of a file together, then each second one with
    /// the others' first: what was taken is refused no more. A remedy whose name another
    /// type takes is no remedy to take.
    #[test]
    fn every_remedy_taken_leaves_nothing_to_refuse() {
        let mut left = Vec::new();
        for (path, chunks, _) in rows() {
            let (root, _) = path.split_once("/src/").unwrap();
            let scan = scan_tree(&BTreeMap::from([(path.clone(), chunks.clone())]));
            let remedies: Vec<(&str, &Home, Option<&Home>)> = scan
                .findings
                .iter()
                .filter_map(|finding| match &finding.breach {
                    Breach::Name {
                        name, home, second, ..
                    } => Some((
                        name.as_str(),
                        home,
                        second.as_ref().map(|second| &second.home),
                    )),
                    Breach::Slot { .. } | Breach::Vacant { .. } | Breach::Climb { .. } => None,
                })
                .collect();
            let firsts = (!remedies.is_empty()).then_some(None);
            let seconds = (0..remedies.len()).filter(|&at| remedies[at].2.is_some());
            for in_second in firsts.into_iter().chain(seconds.map(Some)) {
                let taken: BTreeMap<&str, &Home> = remedies
                    .iter()
                    .enumerate()
                    .map(|(at, (name, home, second))| {
                        let second = second.filter(|_| in_second == Some(at));
                        (*name, second.unwrap_or(home))
                    })
                    .filter(|(_, home)| home.holder != Some(Holder::Type))
                    .collect();
                let imports = chunks.iter().filter(|chunk| chunk.starts_with("use "));
                let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for chunk in chunks.iter().filter(|chunk| !chunk.starts_with("use ")) {
                    let moved = declares(chunk).and_then(|name| Some((name, *taken.get(name)?)));
                    let (file, chunk) = match moved {
                        Some((name, home)) => (
                            format!("{root}/src/{}", home.path),
                            renamed(chunk, name, &home.name),
                        ),
                        None => (path.clone(), chunk.clone()),
                    };
                    files
                        .entry(file)
                        .or_insert_with(|| imports.clone().cloned().collect())
                        .push(chunk);
                }
                for (file, chunks) in &files {
                    let mut declared: Vec<&str> =
                        chunks.iter().filter_map(|chunk| declares(chunk)).collect();
                    declared.sort_unstable();
                    let whole = declared.len();
                    declared.dedup();
                    assert_eq!(declared.len(), whole, "{path}: {file} {chunks:?}");
                }
                // The one of a file's hosts left alone there may be asked for one more name.
                let corner = in_second.is_some() && remedies.len() > 1;
                for finding in scan_tree(&files).findings {
                    if let Breach::Name { name, fact, .. } = &finding.breach
                        && taken.values().any(|home| home.name == *name)
                        && !(corner && matches!(fact, Fact::MoreThanItsModule { alone: true, .. }))
                    {
                        left.push(format!(
                            "{path} {chunks:?}\n  taken as {files:?}\n  {finding}"
                        ));
                    }
                }
            }
        }
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    /// `source` at each of `files` under `root`.
    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, source) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, source).unwrap();
        }
    }

    const MISNAMED: &[(&str, &str)] = &[
        (
            "apps/nestrs-foo/src/module.rs",
            "#[nest_rs::core::module]\npub struct FooModule;",
        ),
        (
            "crates/features/src/orders/http/controller.rs",
            "#[nest_rs::http::controller]\npub struct OrderController;",
        ),
    ];

    /// A folder called `apps` or `features` is anyone's: the first word of a name is asked
    /// where a nestrs workspace holds the crate.
    #[test]
    fn a_crate_is_an_app_by_its_workspace_s_manifest_alone() {
        for (manifest, refused) in [
            (None, 0),
            (Some("[workspace]\nmembers = [\"apps/*\"]\n"), 0),
            (Some(WORKSPACE), 2),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), MISNAMED);
            if let Some(manifest) = manifest {
                write(dir.path(), &[("Cargo.toml", manifest)]);
            }
            let scan = scan(dir.path()).unwrap();
            assert_eq!(scan.checked, 2);
            assert_eq!(
                scan.findings.len(),
                refused,
                "{manifest:?}: {:?}",
                scan.findings
            );
        }
    }

    /// A crate whose files are named for what they expand or witness answers for its paths
    /// alone: a `proc-macro` one, and one its workspace keeps from publishing beside one it
    /// publishes. No app is: where every crate is kept, none is kept apart.
    #[test]
    fn a_crate_that_expands_or_witnesses_answers_for_its_paths_alone() {
        const PLAIN: &str = "[package]\nname = \"probe\"\n";
        const EXPANDS: &str = "[package]\nname = \"probe\"\n[lib]\nproc-macro = true\n";
        const KEPT: &str = "[package]\nname = \"probe\"\npublish = false\n";
        const LIBRARY: &str = "[workspace]\nmembers = [\"crates/*\"]\n";
        for (root, beside, own, names) in [
            (Some(LIBRARY), PLAIN, PLAIN, 1),
            (Some(LIBRARY), PLAIN, EXPANDS, 0),
            (Some(WORKSPACE), PLAIN, EXPANDS, 0),
            (Some(LIBRARY), PLAIN, KEPT, 0),
            (Some(LIBRARY), KEPT, KEPT, 1),
            (Some(WORKSPACE), PLAIN, KEPT, 1),
            // Its neighbour is another project's.
            (None, PLAIN, KEPT, 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            write(
                dir.path(),
                &[
                    ("crates/beside/Cargo.toml", beside),
                    ("crates/probe/Cargo.toml", own),
                    (
                        "crates/probe/src/resolver.rs",
                        "pub struct Written;\nmod a { mod b { use super::super::Above; } }",
                    ),
                ],
            );
            if let Some(root) = root {
                write(dir.path(), &[("Cargo.toml", root)]);
            }
            let scan = scan(dir.path()).unwrap();
            let (paths, refused): (Vec<_>, Vec<_>) = scan
                .findings
                .iter()
                .partition(|finding| matches!(finding.breach, Breach::Climb { .. }));
            assert_eq!(paths.len(), 1, "{root:?} {own}");
            assert_eq!(refused.len(), names, "{root:?} {own}: {refused:?}");
            assert_eq!(scan.checked, names, "{root:?} {own}");
        }
    }

    /// A workspace answers for itself: one inside another is read from its own root, and one
    /// inside none from any folder above it.
    #[test]
    fn a_scan_stops_at_a_workspace_inside_another() {
        for (above, read) in [(None, 1), (Some("[workspace]\n"), 0)] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &[("demo/Cargo.toml", WORKSPACE)]);
            write(
                dir.path(),
                &[("demo/crates/features/src/principal.rs", "pub struct Desk;")],
            );
            if let Some(manifest) = above {
                write(dir.path(), &[("Cargo.toml", manifest)]);
            }
            assert_eq!(scan(dir.path()).unwrap().checked, read, "{above:?}");
            assert_eq!(scan(&dir.path().join("demo")).unwrap().checked, 1);
        }
    }

    #[test]
    fn a_root_manifest_that_does_not_parse_fails_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), MISNAMED);
        write(dir.path(), &[("Cargo.toml", "[half")]);
        let refused = scan(dir.path()).unwrap_err().to_string();
        assert!(refused.contains("Cargo.toml"), "{refused}");
    }

    /// Where a file stands is read off its own folders and its workspace's manifest, so a
    /// scan given any folder above `src/` refuses the same names in the same words.
    #[test]
    fn a_scan_answers_the_same_from_any_folder_above_the_source() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &MISNAMED[1..]);
        write(dir.path(), &[("Cargo.toml", WORKSPACE)]);
        let said = |root: &Path| {
            let scan = scan(root).unwrap();
            let [finding] = scan.findings.as_slice() else {
                panic!("one name refused: {:?}", scan.findings);
            };
            let printed = finding.to_string();
            printed.split_once('\n').unwrap().1.to_owned()
        };
        let from_the_root = said(dir.path());
        assert!(
            from_the_root.contains("`OrdersController`"),
            "{from_the_root}"
        );
        for below in ["crates", "crates/features", "crates/features/src/.."] {
            assert_eq!(said(&dir.path().join(below)), from_the_root, "{below}");
        }
    }
}
