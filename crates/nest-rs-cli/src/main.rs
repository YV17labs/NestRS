#![expect(
    clippy::print_stderr,
    reason = "a command-line tool's output is its interface; tracing is for the apps it scaffolds"
)]

use clap::Parser;

use nest_rs_cli::{cli, error};

fn main() {
    // `--version` / `-V` answered here rather than through clap's flag, so both
    // spellings print what `nestrs version` prints.
    let cli = if std::env::args()
        .nth(1)
        .is_some_and(|a| a == "--version" || a == "-V")
        && std::env::args().count() == 2
    {
        cli::Cli {
            command: cli::Command::Version,
        }
    } else {
        cli::Cli::parse()
    };
    match cli::run(cli) {
        Ok(()) => {}
        Err(error::CliError::Ended(code)) => std::process::exit(code),
        Err(err) => {
            eprintln!("error: {}", error::chain(&err));
            std::process::exit(1);
        }
    }
}
