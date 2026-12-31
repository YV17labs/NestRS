//! [`Ended`] — the end of a command that did not do everything asked: its last line, and the
//! code it exits with.

use std::fmt;
use std::io::Write as _;

use nest_rs_core::__private::{LineSafe, Received, flush_console};
use nest_rs_database::__private::target::ORM;

/// Why a command of the ORM did not do what it was asked.
#[derive(Debug)]
pub struct Ended {
    code: u8,
    message: &'static str,
    fields: Vec<(&'static str, String)>,
}

/// Every field a last line may hold, texts then numbers: the names an operator filters
/// on, and what the event is filed with.
macro_rules! fields {
    ([$($text:literal)*] [$($number:literal)*]) => {
        const FIELDS: &[&str] = &[$($text,)* $($number,)*];

        impl Ended {
            fn file(&self) {
                tracing::error!(
                    target: ORM,
                    {
                        $($text = self.field($text),)*
                        $($number = self.field($number).and_then(|value| value.parse::<u64>().ok()),)*
                    },
                    "{}",
                    self.message,
                );
            }
        }
    };
}

fields!(
    ["signal" "migration" "seeder" "at" "code" "error" "hint" "because" "table" "column"
        "constraint" "type" "why" "database" "to_go_on" "to_write" "remedy" "outcome" "since" "from"]
    ["done" "left" "waited_ms" "pid"]
);

impl Ended {
    /// A refusal or a failure.
    pub(crate) fn failed(message: &'static str) -> Self {
        Self {
            code: 1,
            message,
            fields: Vec::new(),
        }
    }

    /// The process was asked to stop, which `message` says of what it did.
    pub(crate) fn stopped(message: &'static str, signal: Received) -> Self {
        Self {
            code: signal.exit_code(),
            ..Self::failed(message).with("signal", signal.name())
        }
    }

    /// Refused before anything was applied or undone.
    pub(crate) fn refused(why: impl ToString) -> Self {
        Self::failed("nothing was run").with("why", why)
    }

    /// Refused or failed before a file was written.
    pub(crate) fn unwritten(why: impl ToString) -> Self {
        Self::failed("nothing was written").with("why", why)
    }

    /// `name` holds `value`, whatever it held before.
    pub(crate) fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        debug_assert!(FIELDS.contains(&name), "`{name}` is no field of the list");
        let value = value.to_string();
        match self.fields.iter_mut().find(|(held, _)| *held == name) {
            Some((_, held)) => *held = value,
            None => self.fields.push((name, value)),
        }
        self
    }

    pub(crate) fn with_some(self, name: &'static str, value: Option<impl ToString>) -> Self {
        match value {
            Some(value) => self.with(name, value),
            None => self,
        }
    }

    pub(crate) fn field(&self, name: &str) -> Option<&str> {
        let (_, value) = self.fields.iter().find(|(held, _)| *held == name)?;
        Some(value)
    }

    /// Say it last, as a block a person reads where the console writes `text`, and as one
    /// event anywhere else: the code to exit with.
    pub(crate) fn say(self, text: bool) -> u8 {
        flush_console();
        let mut out = std::io::stdout().lock();
        let printed = text
            && out
                .write_all(format!("ERROR {self}\n").as_bytes())
                .and_then(|()| out.flush())
                .is_ok();
        drop(out);
        if !printed {
            self.file();
        }
        self.code
    }
}

/// What it says, then a line per field.
impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)?;
        for (name, value) in &self.fields {
            let name = name.replace('_', " ");
            write!(f, "\n      {name:<10} {}", LineSafe(value))?;
        }
        Ok(())
    }
}

impl std::error::Error for Ended {}

#[cfg(test)]
mod tests {
    use nest_rs_testing::LogCapture;

    use super::*;

    #[test]
    fn every_field_of_the_list_reaches_the_event() {
        let logs = LogCapture::install();
        let ended = FIELDS
            .iter()
            .enumerate()
            .fold(Ended::failed("migration failed"), |ended, (at, name)| {
                ended.with(name, "replaced").with(name, at)
            });
        assert_eq!(ended.say(false), 1);
        let event = logs.expect_one(ORM, "migration failed");
        assert_eq!(event.level, "error");
        for (at, name) in FIELDS.iter().enumerate() {
            assert_eq!(event.field(name), Some(at.to_string()), "{name}");
        }
    }

    #[test]
    fn a_block_gives_a_field_a_line_and_no_value_forges_one() {
        let ended = Ended::refused("one\nline").with("waited_ms", 3);
        assert_eq!(
            ended.to_string(),
            "nothing was run\n      why        one\\nline\n      waited ms  3"
        );
    }
}
