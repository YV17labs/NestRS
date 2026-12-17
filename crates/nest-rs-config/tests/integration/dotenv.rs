//! The cascade's refusals around `<PREFIX>_ENV` — the variable that chooses
//! which `.env` files to read, and therefore can never usefully live in one.

use nest_rs_config::Environment;

/// Unset on the process, declared in the file: the file matches the resolution
/// by absence only, and still aborts.
#[test]
#[should_panic(
    expected = "is set in the `.env` cascade, but the process environment does not carry it"
)]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_environment_written_into_the_cascade_aborts() {
    figment::Jail::expect_with(|jail| {
        jail.create_file(".env", &format!("{}=production\n", Environment::var_name()))?;
        nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Production);
        Ok(())
    });
}

/// Set on the process to one thing, declared in the file as another: abort,
/// naming neither value.
#[test]
#[should_panic(expected = "but the process environment carries another value")]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_environment_contradicted_by_the_cascade_aborts() {
    figment::Jail::expect_with(|jail| {
        jail.set_env(Environment::var_name(), "production");
        jail.create_file(
            ".env",
            &format!("{}=development\n", Environment::var_name()),
        )?;
        nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Production);
        Ok(())
    });
}

/// Neither the file's value nor the process's is said: a deployment's config is
/// somebody's data.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_cascade_s_refusal_quotes_no_value() {
    figment::Jail::expect_with(|jail| {
        jail.set_env(Environment::var_name(), "sk_live_process");
        jail.create_file(
            ".env",
            &format!("{}=sk_live_file\n", Environment::var_name()),
        )?;
        let refused = std::panic::catch_unwind(|| {
            nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Production);
        })
        .expect_err("the cascade aborts");
        let said = refused
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        assert!(said.contains(&Environment::var_name()), "{said}");
        assert!(!said.contains("sk_live"), "{said}");
        Ok(())
    });
}

/// Restating a value the process actually carries is redundant, not wrong.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_environment_restated_by_the_cascade_is_tolerated() {
    figment::Jail::expect_with(|jail| {
        jail.set_env(Environment::var_name(), "development");
        jail.create_file(
            ".env",
            &format!("{}=development\n", Environment::var_name()),
        )?;
        nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Development);
        Ok(())
    });
}

/// A value the cascade drops leaves nothing behind but the event.
mod refusals_are_reported {
    use std::io::Write;

    use nest_rs_config::Environment;
    use nest_rs_testing::LogCapture;

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asserts what the cascade wrote into the process environment"
    )]
    fn a_malformed_line_is_counted_and_named_with_its_file() {
        figment::Jail::expect_with(|jail| {
            let logs = LogCapture::install();
            jail.create_file(
                ".env",
                "GOOD_ONE=kept\nno-equals-here\nalso-missing-an-equals\n",
            )?;
            nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Development);
            assert_eq!(std::env::var("GOOD_ONE").unwrap(), "kept");

            let event = logs.expect_one("nest_rs::config", "skipped malformed .env lines");
            assert_eq!(event.level, "warn");
            assert_eq!(event.field("skipped").as_deref(), Some("2"));
            assert!(
                event.field("path").is_some_and(|p| p.contains(".env")),
                "the event names the file, got {:?}",
                event.fields,
            );
            Ok(())
        });
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_file_that_is_present_but_unreadable_is_reported_rather_than_skipped_silently() {
        figment::Jail::expect_with(|jail| {
            let logs = LogCapture::install();
            let path = std::path::Path::new(".env");
            let mut file = std::fs::File::create(path).expect("create the .env");
            file.write_all(&[b'A', b'=', 0xff, 0xfe, b'\n'])
                .expect("write invalid UTF-8");
            drop(file);

            nest_rs_config::load_cascade(std::path::Path::new("."), Environment::Development);

            let event = logs.expect_one("nest_rs::config", "skipping unreadable .env file");
            assert_eq!(event.level, "warn");
            assert!(
                event.field("error").is_some(),
                "the event carries the io error, got {:?}",
                event.fields,
            );
            let _ = jail;
            Ok(())
        });
    }
}

/// A non-UTF-8 value in the real environment answers `None` and suppresses the
/// cascade, so the event is the only trace of it.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_non_utf8_environment_variable_is_reported_before_it_suppresses_the_cascade() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use nest_rs_testing::LogCapture;

    figment::Jail::expect_with(|jail| {
        let logs = LogCapture::install();
        jail.set_env(
            "FIXTURE_BROKEN_VALUE",
            OsStr::from_bytes(&[0xff, 0xfe]).to_string_lossy(),
        );
        // `set_env` round-trips through `String`, so the raw bytes go directly.
        // SAFETY: single-threaded test, and `Jail` restores the environment.
        #[expect(
            unsafe_code,
            reason = "the branch under test needs non-UTF-8 bytes, which only set_var writes; Jail restores the environment"
        )]
        unsafe {
            std::env::set_var("FIXTURE_BROKEN_VALUE", OsStr::from_bytes(&[0xff, 0xfe]))
        };

        assert_eq!(
            nest_rs_config::env_var("FIXTURE_BROKEN_VALUE"),
            None,
            "a value that is not a string is treated as unset",
        );

        let event = logs.expect_one(
            "nest_rs::config",
            "environment variable is not valid UTF-8 — treated as unset, cascade suppressed",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("name").as_deref(), Some("FIXTURE_BROKEN_VALUE"));
        Ok(())
    });
}

/// What `main`'s first line finds: the kernel published the cascade before the
/// runtime existed, so a binary calls nothing for it. A child process, since
/// the cascade is read once per process, from where it runs.
mod published_before_main {
    const CHILD_TEST: &str = "dotenv::published_before_main::cascade_child_process";

    #[nest_rs_core::main]
    #[expect(
        clippy::print_stdout,
        reason = "the child's stdout is the protocol its parent test reads"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "what `std::env` holds on `main`'s first line is the assertion"
    )]
    async fn print_what_main_finds() {
        for name in ["CASCADE_PROBE", "CASCADE_DEPLOYED"] {
            println!("{name}={}", std::env::var(name).unwrap_or_default());
        }
    }

    #[test]
    fn cascade_child_process() {
        if crate::is_child() {
            print_what_main_finds();
        }
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn main_reads_the_cascade_on_its_first_line_and_the_deployment_still_wins() {
        figment::Jail::expect_with(|jail| {
            jail.create_file(".env", "CASCADE_PROBE=1\nCASCADE_DEPLOYED=from_file\n")?;

            let child = crate::child(CHILD_TEST)
                .current_dir(jail.directory())
                .env("CASCADE_DEPLOYED", "from_deployment")
                .env_remove("CASCADE_PROBE")
                .output()
                .expect("the child runs");

            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(child.status.success(), "{stdout}");
            assert!(
                stdout.lines().any(|line| line == "CASCADE_PROBE=1"),
                "{stdout}"
            );
            assert!(
                stdout
                    .lines()
                    .any(|line| line == "CASCADE_DEPLOYED=from_deployment"),
                "the deployment's value wins over the file's: {stdout}",
            );
            Ok(())
        });
    }

    /// The cascade loads before any subscriber exists, so what it reports
    /// goes to stderr rather than to nobody — and never quotes the line.
    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn what_the_cascade_reports_before_any_subscriber_reaches_stderr() {
        figment::Jail::expect_with(|jail| {
            jail.create_file(".env", "CASCADE_PROBE=1\nsk_live_no_equals_sign\n")?;

            let child = crate::child(CHILD_TEST)
                .current_dir(jail.directory())
                .env_remove("CASCADE_PROBE")
                .output()
                .expect("the child runs");

            let stdout = String::from_utf8_lossy(&child.stdout);
            let stderr = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{stdout}{stderr}");
            let said: Vec<&str> = stderr
                .lines()
                .filter(|line| line.contains("skipped malformed .env lines"))
                .collect();
            assert_eq!(said.len(), 1, "one line, on stderr: {stderr}");
            assert!(said[0].starts_with("nestrs: "), "{}", said[0]);
            assert!(said[0].contains("skipped=1"), "{}", said[0]);
            assert!(said[0].contains(".env"), "the file it read: {}", said[0]);
            assert!(
                !stderr.contains("sk_live"),
                "the line is never quoted: {stderr}"
            );
            Ok(())
        });
    }
}

/// `load_cascade` called by hand writes nothing to stderr: what it skips goes to
/// the subscriber its caller installed (`refusals_are_reported`). A child
/// process, since a test cannot read its own stderr.
mod loaded_by_the_caller {
    use nest_rs_config::{Environment, load_cascade};

    const CHILD_TEST: &str = "dotenv::loaded_by_the_caller::loading_child_process";

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "what `load_cascade` wrote into `std::env` proves the child ran it"
    )]
    fn loading_child_process() {
        if crate::is_child() {
            load_cascade(std::path::Path::new("."), Environment::Development);
            let probe = std::env::var("CASCADE_PROBE").unwrap_or_default();
            println!("\nCASCADE_PROBE={probe}");
        }
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn what_load_cascade_skips_is_never_written_to_stderr() {
        figment::Jail::expect_with(|jail| {
            jail.create_file(".env", "CASCADE_PROBE=1\nno-equals-here\n")?;
            std::fs::write(".env.development", [b'A', b'=', 0xff, 0xfe, b'\n'])
                .expect("write invalid UTF-8");

            let child = crate::child(CHILD_TEST)
                .current_dir(jail.directory())
                .env_remove("CASCADE_PROBE")
                .output()
                .expect("the child runs");

            let stdout = String::from_utf8_lossy(&child.stdout);
            let stderr = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{stdout}{stderr}");
            assert!(
                stdout.lines().any(|line| line == "CASCADE_PROBE=1"),
                "{stdout}"
            );
            assert!(!stderr.contains(".env"), "{stderr}");
            Ok(())
        });
    }
}

/// A process that declares no environment runs as production from its first
/// line: the cascade it publishes is production's, never development's.
mod an_undeclared_process {
    use nest_rs_config::{ConfigService, Environment, var_name};

    const CHILD_TEST: &str = "dotenv::an_undeclared_process::undeclared_child_process";

    const NAMESPACE: &str = "undeclared_probe";

    #[nest_rs_core::main]
    #[expect(
        clippy::print_stdout,
        reason = "the child's stdout is the protocol its parent test reads"
    )]
    async fn print_what_an_undeclared_process_resolves() {
        let picked = ConfigService::for_namespace(NAMESPACE)
            .get("PICK")
            .expect("a plain read")
            .unwrap_or_default();
        println!("ENVIRONMENT={}", Environment::from_env().as_str());
        println!("PICK={picked}");
    }

    #[test]
    fn undeclared_child_process() {
        if crate::is_child() {
            print_what_an_undeclared_process_resolves();
        }
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn reads_the_production_files_and_never_the_development_ones() {
        figment::Jail::expect_with(|jail| {
            let pick = var_name(NAMESPACE, "PICK");
            jail.create_file(".env.development", &format!("{pick}=dev\n"))?;
            jail.create_file(".env.production", &format!("{pick}=prod\n"))?;

            let child = crate::child(CHILD_TEST)
                .current_dir(jail.directory())
                .env_remove(Environment::var_name())
                .env_remove(&pick)
                .output()
                .expect("the child runs");

            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(child.status.success(), "{stdout}");
            assert!(
                stdout.lines().any(|line| line == "ENVIRONMENT=production"),
                "{stdout}"
            );
            assert!(
                stdout.lines().any(|line| line == "PICK=prod"),
                "an undeclared process reads .env.production: {stdout}"
            );
            Ok(())
        });
    }
}
