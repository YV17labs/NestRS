//! [`Piece`] — one change of the schema, and what undoes it, until a file holds it.

use super::notes::{commented, note};

/// Where a change stands among the files.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Place {
    /// Beside those next to it: it is quick, and it can be undone.
    Shared,
    /// In a file of its own: it holds a lock for as long as it reads a table, it cannot be undone,
    /// what follows needs it committed, or it is still to write.
    Alone,
    /// In a file of its own, outside a transaction.
    Outside,
}

/// How a change is undone.
#[derive(Clone, Debug)]
pub(super) enum Undone {
    By(Vec<String>),
    /// Never, and why.
    Never(String),
}

/// One change, each line of it a statement or a comment.
#[derive(Clone, Debug)]
pub(super) struct Piece {
    /// The name of a file it is the first of.
    pub(super) name: String,
    pub(super) place: Place,
    pub(super) up: Vec<String>,
    /// What runs on the scratch database in place of `up`, where a part of it is still to write.
    pub(super) rehearsed: Option<Vec<String>>,
    pub(super) undone: Undone,
}

impl Piece {
    pub(super) fn shared(name: String, up: Vec<String>, down: Vec<String>) -> Self {
        Self {
            name,
            place: Place::Shared,
            up,
            rehearsed: None,
            undone: Undone::By(down),
        }
    }

    pub(super) fn alone(name: String, up: Vec<String>, undone: Undone) -> Self {
        Self {
            place: Place::Alone,
            undone,
            ..Self::shared(name, up, Vec::new())
        }
    }

    /// The rows of the table `of` that stand held to `constraint`, which each written since is
    /// already.
    pub(super) fn validate(name: String, of: &str, constraint: &str, fails: String) -> Self {
        let up = vec![
            note(&format!(
                "reads every row of {of}, which is read and written meanwhile"
            )),
            fails,
            format!("ALTER TABLE {of} VALIDATE CONSTRAINT {constraint};"),
        ];
        let down = vec!["-- nothing: the constraint leaves with the file that added it".into()];
        Self::alone(name, up, Undone::By(down))
    }

    /// What applies it on the scratch database, as one exchange.
    pub(super) fn plays(&self) -> String {
        self.rehearsed.as_ref().unwrap_or(&self.up).join("\n")
    }

    /// What undoes it, where a statement does.
    pub(super) fn undoes(&self) -> Option<String> {
        match &self.undone {
            Undone::By(down) if down.iter().any(|line| !line.starts_with("--")) => {
                Some(down.join("\n"))
            }
            _ => None,
        }
    }

    /// Leave it to the developer, for Postgres refused it in these `words`.
    pub(super) fn refused(&mut self, words: &str) {
        let refused = format!("to write: Postgres refuses this as it stands: {words}");
        self.up = left(&refused, &self.up);
        self.place = Place::Alone;
        self.undone_left("to write: what undoes it");
    }

    /// Leave what undoes it to the developer, for Postgres refused that in these `words`.
    pub(super) fn undone_refused(&mut self, words: &str) {
        self.undone_left(&format!(
            "to write: what undoes it. Postgres refuses this: {words}"
        ));
        if self.place == Place::Shared {
            self.place = Place::Alone;
        }
    }

    /// Leave what undoes it to the developer for this `why`, unless it was already.
    fn undone_left(&mut self, why: &str) {
        let undoes = self.undoes().is_some();
        if let Undone::By(down) = &mut self.undone
            && undoes
        {
            *down = left(why, down);
        }
    }
}

/// `lines` to be written again, `why` first.
fn left(why: &str, lines: &[String]) -> Vec<String> {
    let lines = lines.iter().map(|line| match line.starts_with("--") {
        true => line.clone(),
        false => commented(line),
    });
    [note(why)].into_iter().chain(lines).collect()
}
