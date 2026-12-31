//! Covers `src/draft/`: what is drafted is applied, undone and applied again by the very runner an
//! app's `migrate` binary is.
//!
//! Its entities are linked beside the suite's others: the key of a relation they say of `post` is a
//! key of the blog's `Post` too, where it has that column.

mod answer;
mod drafting;
mod drawn;
mod large;
mod question;
mod tables;

use nest_rs_database::__private::EntityInfo;
use nest_rs_orm::__private::{Answer, DraftFile, Ended, Outcome, drafted};

use crate::child::{Folder, Migrate};
use crate::lab::Lab;

/// A workspace whose migrations are drafted, and the database its developer applies them to.
pub(crate) struct Bench {
    pub(crate) lab: Lab,
    folder: Folder,
    files: usize,
    /// The schema the last draft was drawn on.
    before: Vec<String>,
    /// What the app keeps for good.
    pub(crate) keeping: Vec<String>,
}

/// What a draft wrote, and what it said.
pub(crate) type Drawn = (Vec<DraftFile>, Vec<String>);

impl Bench {
    /// One whose first migration is `first`, where it is not empty.
    pub(crate) async fn new(first: &str) -> Self {
        let mut bench = Self {
            lab: Lab::new().await,
            folder: Folder::new(&[]),
            files: 0,
            before: Vec::new(),
            keeping: Vec::new(),
        };
        if !first.is_empty() {
            bench.write(&format!(
                "{first}\n\n-- cannot be undone: it is the first\n"
            ));
            bench.up();
        }
        bench
    }

    fn write(&mut self, sql: &str) {
        self.files += 1;
        let name = format!("{:03}_draft", self.files);
        self.folder.write(&name, sql);
    }

    /// Do what a draft left to the developer: write each second text in place of the first, and take
    /// off the lines that say so.
    #[track_caller]
    pub(crate) fn correct(&self, written: &[(&str, &str)]) {
        let mut left: Vec<_> = written.iter().map(|(left, _)| left).collect();
        for file in std::fs::read_dir(self.folder.path()).expect("the folder") {
            let file = file.expect("a file").path();
            let mut sql = std::fs::read_to_string(&file).expect("its text");
            left.retain(|left| !sql.contains(**left));
            for (left, written) in written {
                sql = sql.replace(left, written);
            }
            let lines = sql.lines().filter_map(|line| {
                let (kept, noted) = line.split_once("-- to write: ").unwrap_or((line, ""));
                (noted.is_empty() || !kept.is_empty()).then(|| kept.trim_end())
            });
            let lines: Vec<_> = lines.collect();
            std::fs::write(&file, lines.join("\n") + "\n").expect("written");
        }
        assert!(left.is_empty(), "{left:?} is in no file");
    }

    fn migrate(&self) -> Migrate {
        self.folder.on(self.lab.url())
    }

    #[track_caller]
    pub(crate) fn up(&self) {
        self.migrate().run("up", 0);
    }

    /// Apply each file, `between` being run after each but the last.
    pub(crate) async fn up_beside(&mut self, between: &str) {
        for file in 1..self.files {
            let to = format!("up --to {file:03}_draft");
            self.migrate().run(&to, 0);
            self.lab.execute(between).await;
        }
        self.up();
    }

    /// What `up` prints where the rows refuse a file.
    #[track_caller]
    pub(crate) fn fails(&self) -> String {
        self.migrate().run("up", 1)
    }

    #[track_caller]
    pub(crate) fn down(&self, count: usize) {
        self.migrate().run(&format!("down {count}"), 0);
    }

    /// What `entities` lack once the migrations written so far are applied to another database,
    /// `answers` being the flags given.
    pub(crate) async fn asked(
        &self,
        entities: &[&'static EntityInfo],
        answers: &str,
    ) -> Result<Outcome, Ended> {
        self.answered(entities, &flags(answers)).await
    }

    async fn answered(
        &self,
        entities: &[&'static EntityInfo],
        answers: &[Answer],
    ) -> Result<Outcome, Ended> {
        let scratch = self.scratch().await;
        drafted(
            scratch.scratch(),
            entities,
            "drafted",
            answers,
            &self.keeping,
        )
        .await
    }

    /// Another database, the migrations written so far applied to it.
    async fn scratch(&self) -> Lab {
        let scratch = Lab::new().await;
        if self.files > 0 {
            self.folder.on(scratch.url()).run("up", 0);
        }
        scratch
    }

    /// A draft of `entities` writes nothing with the answers of each of `cases`, for the reason
    /// beside them. One database serves them all: each is refused before a statement is played.
    pub(crate) async fn refuses(&self, entities: &[&'static EntityInfo], cases: &[(&str, &str)]) {
        let scratch = self.scratch().await;
        for (answers, why) in cases {
            let (on, answers, keeping) = (scratch.scratch(), &flags(answers), &self.keeping);
            let asked = drafted(on, entities, "drafted", answers, keeping).await;
            let ended = asked.expect_err(why).to_string();
            let said = ended.strip_prefix("nothing was written\n      why        ");
            assert_eq!(said.unwrap_or(&ended), *why);
        }
    }

    /// A draft of `entities`, whose files are written after the others.
    async fn drafts(&mut self, entities: &[&'static EntityInfo], answers: &str) -> Outcome {
        let outcome = self.asked(entities, answers).await.expect("a draft");
        self.before = self.lab.schema().await;
        if let Outcome::Drafted { files, .. } = &outcome {
            files.iter().for_each(|file| self.write(&file.sql));
        }
        outcome
    }

    /// Its files, none where it asks, and what it prints.
    pub(crate) async fn printed(
        &mut self,
        entities: &[&'static EntityInfo],
        answers: &str,
    ) -> (Vec<DraftFile>, String) {
        let outcome = self.drafts(entities, answers).await;
        let printed = outcome.to_string();
        match outcome {
            Outcome::Drafted { files, .. } => (files, printed),
            Outcome::Asked { .. } => (Vec::new(), printed),
        }
    }

    /// The files of one no question stops, and what it said.
    pub(crate) async fn drawn(&mut self, entities: &[&'static EntityInfo]) -> Drawn {
        match self.drafts(entities, "").await {
            Outcome::Drafted { files, said, .. } => (files, said),
            asked @ Outcome::Asked { .. } => panic!("files: {asked}"),
        }
    }

    /// Apply what [`drawn`](Self::drawn) wrote, undo it and apply it again: the schema is what it
    /// was, then what it became, and another draft writes nothing.
    pub(crate) async fn holds(&mut self, files: usize, entities: &[&'static EntityInfo]) {
        let before = self.before.clone();
        self.up();
        let after = self.lab.schema().await;
        self.down(files);
        assert_eq!(self.lab.schema().await, before, "undone");
        self.up();
        assert_eq!(self.lab.schema().await, after, "applied again");
        let (again, said) = self.drawn(entities).await;
        assert_eq!(again, [], "{said:#?}");
    }
}

/// Each of `flags`, as the command reads them.
fn flags(flags: &str) -> Vec<Answer> {
    let words: Vec<_> = flags.split_whitespace().collect();
    let answers = words.chunks(2).map(|answer| match answer {
        ["--rename", word] => {
            let (old, new) = word.rsplit_once('=').expect("a rename");
            Answer::Rename(old.into(), new.into())
        }
        ["--new", word] => Answer::New((*word).into()),
        ["--keep", word] => Answer::Keep((*word).into()),
        ["--drop", word] => Answer::Drop((*word).into()),
        ["--reorder", word] => Answer::Reorder((*word).into()),
        _ => panic!("no answer: {answer:?}"),
    });
    answers.collect()
}
