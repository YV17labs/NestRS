//! Covers `src/draft/`: what is drafted is applied, undone and applied again by the very runner an
//! app's `migrate` binary is.

mod drafting;
mod tables;

use nest_rs_database::__private::EntityInfo;
use nest_rs_orm::__private::{DraftFile, Ended, Outcome, drafted};

use crate::child::{Folder, Migrate};
use crate::lab::Lab;

/// A workspace whose migrations are drafted, and the database its developer applies them to.
pub(crate) struct Bench {
    pub(crate) lab: Lab,
    folder: Folder,
    files: usize,
    /// The schema the last draft was drawn on.
    before: Vec<String>,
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

    /// What `up` prints where the rows refuse a file.
    #[track_caller]
    pub(crate) fn fails(&self) -> String {
        self.migrate().run("up", 1)
    }

    #[track_caller]
    pub(crate) fn down(&self, count: usize) {
        self.migrate().run(&format!("down {count}"), 0);
    }

    /// What `entities` lack once the migrations written so far are applied to another database.
    pub(crate) async fn asked(&self, entities: &[&'static EntityInfo]) -> Result<Outcome, Ended> {
        let scratch = Lab::new().await;
        if self.files > 0 {
            self.folder.on(scratch.url()).run("up", 0);
        }
        drafted(scratch.scratch(), entities, "drafted").await
    }

    /// As [`asked`](Self::asked), its files written after the others.
    pub(crate) async fn drawn(&mut self, entities: &[&'static EntityInfo]) -> Drawn {
        match self.asked(entities).await.expect("a draft") {
            Outcome::Drafted { files, said } => {
                self.before = self.lab.schema().await;
                files.iter().for_each(|file| self.write(&file.sql));
                (files, said)
            }
            other => panic!("files: {other:?}"),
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
