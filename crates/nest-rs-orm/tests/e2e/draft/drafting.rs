//! Covers `src/draft/drafting.rs`, `columns.rs`, `indexes.rs`, `foreign_keys.rs` and `labels.rs`
//! where a table stands: each change is drafted from what an entity says, applied on rows, undone,
//! and applied again.

#![expect(
    dead_code,
    reason = "an entity is declared for its table, and no test reads a row of one"
)]

use nest_rs_database::__private::{
    BelongsTo, Decimal, Entity, EntityInfo, LocalDateTime, Timestamp,
};
use nest_rs_orm::__private::{Answer, DraftFile, Outcome, Question};
use nest_rs_orm_macros::{column_enum, column_group, entity};
use uuid::Uuid;

use super::Bench;
use super::drawn::{Drawn, Draws, apart, gap, is_sized};

/// A table that stands, and what an entity says of it.
struct Change {
    stands: &'static str,
    rows: &'static str,
    entities: Vec<&'static EntityInfo>,
    /// Each line of the draft.
    said: &'static [&'static str],
    /// What the developer writes in place of what is left to write.
    written: &'static [(&'static str, &'static str)],
    /// The code the rows make `migrate up` fail with, and what corrects them.
    first: Option<(&'static str, &'static str)>,
    /// What is true of the rows once each file is applied.
    holds: &'static str,
    undone: bool,
}

impl Change {
    fn of<E: Entity>(stands: &'static str, rows: &'static str) -> Self {
        Self {
            stands,
            rows,
            entities: vec![E::info()],
            said: &[],
            written: &[],
            first: None,
            holds: "true",
            undone: true,
        }
    }

    /// Draft it, hold it to all it says, and answer its files.
    async fn drafted(self) -> Vec<String> {
        let mut bench = Bench::new(self.stands).await;
        bench.lab.execute(self.rows).await;
        let (files, said) = bench.drawn(&self.entities).await;
        let text = || {
            let files = files.iter();
            let files = files.map(|file| format!("=== {}\n{}", file.name, file.sql));
            files.collect::<String>()
        };
        assert_eq!(said, self.said, "{}", text());
        bench.correct(self.written);
        if let Some((code, corrected)) = self.first {
            let printed = bench.fails();
            assert!(printed.contains(code), "{code}: {printed}\n{}", text());
            bench.lab.execute(corrected).await;
        }
        if self.undone {
            bench.holds(files.len(), &self.entities).await;
        } else {
            bench.up();
            let (again, said) = bench.drawn(&self.entities).await;
            assert_eq!(again, [], "{said:#?}");
        }
        assert!(bench.lab.is(self.holds).await, "{}\n{}", self.holds, text());
        files.into_iter().map(|file| file.sql).collect()
    }
}

const POST: &str = "\
CREATE TABLE org (id uuid PRIMARY KEY);
CREATE TABLE post (id uuid PRIMARY KEY, title text NOT NULL, votes integer NOT NULL, deleted_at timestamptz);";

const POSTS: &str = "\
INSERT INTO org VALUES ('00000000-0000-0000-0000-000000000001');
INSERT INTO post SELECT gen_random_uuid(), 'Title ' || n, n FROM generate_series(1, 9) n;";

#[entity]
struct Org {
    id: Uuid,
}

#[tokio::test]
async fn a_column_and_its_index_are_added() {
    #[entity]
    struct Post {
        id: Uuid,
        title: String,
        votes: i32,
        #[column(unique)]
        slug: Option<String>,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        said: &[
            r#"Post.slug: no column "slug"; added as text, may be null"#,
            "Post.slug: no unique index on (slug) where deleted_at is null; built",
        ],
        ..Change::of::<Post>(POST, POSTS)
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "ALTER TABLE post ADD COLUMN slug text;\n\n\
             -- down\nALTER TABLE post DROP COLUMN slug;\n",
            "-- outside a transaction\n\
             -- fails if two rows have the same slug\n\
             CREATE UNIQUE INDEX CONCURRENTLY post_slug_live_key ON post (slug) \
             WHERE deleted_at IS NULL;\n\n\
             -- down\nDROP INDEX CONCURRENTLY post_slug_live_key;\n",
        ]
    );
}

#[tokio::test]
async fn a_column_with_a_constant_is_required_at_once() {
    #[column_enum(type = "post_status")]
    enum Status {
        Draft,
        Published,
    }
    #[entity]
    struct Post {
        id: Uuid,
        title: String,
        votes: i32,
        #[column(default = Status::Published)]
        status: Status,
        #[column(default = 0)]
        views: i32,
        created_at: Timestamp,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        said: &[
            r#"Post.status: no column "status"; added as post_status, 'published' for the rows that stand"#,
            r#"Post.views: no column "views"; added as integer, 0 for the rows that stand"#,
            r#"Post.created_at: no column "created_at"; added as timestamptz, now() for the rows that stand"#,
        ],
        holds: "(SELECT count(*) = 9 FROM post WHERE status = 'published' AND views = 0)",
        ..Change::of::<Post>(POST, POSTS)
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "CREATE TYPE post_status AS ENUM ('draft', 'published');\n\n\
          ALTER TABLE post ADD COLUMN status post_status NOT NULL DEFAULT 'published';\n\n\
          ALTER TABLE post ADD COLUMN views integer NOT NULL DEFAULT 0;\n\n\
          ALTER TABLE post ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();\n\n\
          -- down\n\
          ALTER TABLE post DROP COLUMN created_at;\n\n\
          ALTER TABLE post DROP COLUMN views;\n\n\
          ALTER TABLE post DROP COLUMN status;\n\n\
          DROP TYPE post_status;\n"
        ]
    );
}

#[tokio::test]
async fn a_required_column_is_filled_by_the_developer_then_held_to_its_rows() {
    #[entity]
    struct Post {
        id: Uuid,
        title: String,
        votes: i32,
        owner_id: Uuid,
        owner: BelongsTo<Org>,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        entities: vec![Org::info(), Post::info()],
        said: &[
            r#"Post.owner_id: no column "owner_id"; added as uuid; to write: the owner_id of each row that stands"#,
            "Post.owner_id: no index on (owner_id); built",
        ],
        written: &[
            (
                "-- UPDATE post SET owner_id = … WHERE owner_id IS NULL;",
                "UPDATE post SET owner_id = (SELECT id FROM org) WHERE owner_id IS NULL;",
            ),
        ],
        holds: "(SELECT count(*) = 9 FROM post JOIN org ON org.id = owner_id)",
        ..Change::of::<Post>(POST, POSTS)
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "ALTER TABLE post ADD COLUMN owner_id uuid REFERENCES org (id) ON DELETE RESTRICT;\n\n\
             -- from the moment this is applied, a release still running that says nothing of \
             owner_id is refused its inserts, and its updates of a row whose owner_id is null\n\
             -- to have none refused, take two releases: in the first the field is an Option, \
             which it writes, and the rows that stand are filled; in the second it is required\n\
             ALTER TABLE post ADD CONSTRAINT post_owner_id_not_null NOT NULL owner_id NOT VALID;\n\n\
             -- down\nALTER TABLE post ALTER COLUMN owner_id DROP NOT NULL;\n\n\
             ALTER TABLE post DROP COLUMN owner_id;\n",
            "-- to write: the owner_id of each row of post that stands. If one value is right \
             for every row: take this draft back, from its first file (nestrs g migration <name> \
             --remove), write #[column(default = …)], then draft again\n\
             -- UPDATE post SET owner_id = … WHERE owner_id IS NULL;\n\n\
             -- down\n-- nothing: the column leaves with the file that added it\n",
            "-- reads every row of post, which is read and written meanwhile\n\
             -- fails if a row still has a null owner_id; nothing is changed\n\
             ALTER TABLE post VALIDATE CONSTRAINT post_owner_id_not_null;\n\n\
             -- down\n-- nothing: the constraint leaves with the file that added it\n",
            "-- outside a transaction\n\
             CREATE INDEX CONCURRENTLY post_owner_id_idx ON post (owner_id);\n\n\
             -- down\nDROP INDEX CONCURRENTLY post_owner_id_idx;\n",
        ]
    );
}

/// The release still running says nothing of `slug`: what it writes meanwhile is filled or refused.
#[tokio::test]
async fn a_row_written_while_a_required_column_is_filled_stops_no_file() {
    #[entity(table = "post")]
    struct Post {
        id: i64,
        slug: String,
    }
    let mut bench = Bench::new(
        "CREATE TABLE post (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY);
         INSERT INTO post DEFAULT VALUES;",
    )
    .await;
    bench.drawn(&[Post::info()]).await;
    bench.correct(&[(
        "-- UPDATE post SET slug = …",
        "UPDATE post SET slug = 'post-' || id",
    )]);
    let written = "DO $$ BEGIN INSERT INTO post DEFAULT VALUES; \
                   EXCEPTION WHEN not_null_violation THEN NULL; END $$";
    bench.up_beside(written).await;
    let filled = "(SELECT bool_and(slug IS NOT NULL) FROM post)";
    assert!(bench.lab.is(filled).await);
}

#[tokio::test]
async fn a_group_is_one_value_and_none_of_its_columns_is_given_a_default() {
    #[column_group]
    struct Size {
        wide: i32,
        high: Option<i32>,
    }
    const SMALL: Size = Size {
        wide: 1,
        high: None,
    };
    #[entity]
    struct Post {
        id: Uuid,
        title: String,
        votes: i32,
        #[column(default = SMALL)]
        cover: Size,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        said: &[
            r#"Post.cover.wide: no column "cover_wide"; added as integer; to write: the cover_wide of each row that stands"#,
            r#"Post.cover.high: no column "cover_high"; added as integer, may be null"#,
        ],
        written: &[(
            "-- UPDATE post SET cover_wide = … WHERE cover_wide IS NULL;",
            "UPDATE post SET cover_wide = 1 WHERE cover_wide IS NULL;",
        )],
        holds: "(SELECT count(*) = 9 FROM post WHERE cover_wide = 1 AND cover_high IS NULL)",
        ..Change::of::<Post>(POST, POSTS)
    }
    .drafted()
    .await;
    assert_eq!(
        files[1],
        "-- to write: the cover_wide of each row of post that stands\n\
         -- UPDATE post SET cover_wide = … WHERE cover_wide IS NULL;\n\n\
         -- down\n-- nothing: the column leaves with the file that added it\n"
    );
}

#[tokio::test]
async fn a_generated_column_is_added_after_those_it_reads() {
    #[entity]
    struct Post {
        id: Uuid,
        title: String,
        votes: i32,
        #[column(generated)]
        total: i32,
        #[column(generated = virtual)]
        share: i32,
        #[column(generated = virtual)]
        rare: Option<i32>,
        #[column(default = 1)]
        weight: i32,
        #[column(default)]
        code: String,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        said: &[
            r#"Post.weight: no column "weight"; added as integer, 1 for the rows that stand"#,
            r#"Post.code: no column "code"; added as text; to write: the default of Post.code"#,
            r#"Post.total: no column "total"; added as integer; to write: what Post.total is computed from"#,
            r#"Post.share: no column "share"; added as integer; to write: what Post.share is computed from"#,
            r#"Post.rare: no column "rare"; added as integer; to write: what Post.rare is computed from"#,
        ],
        written: &[
            ("(…)", "(votes * weight)"),
            ("DEFAULT …", "DEFAULT 'none'"),
        ],
        holds: "(SELECT sum(total) = 45 AND min(code) = 'none' FROM post)",
        ..Change::of::<Post>(POST, POSTS)
    }
    .drafted()
    .await;
    assert_eq!(
        files[2],
        "-- rewrites every row of post, which no one reads nor writes meanwhile\n\
         ALTER TABLE post ADD COLUMN total integer GENERATED ALWAYS AS (…) STORED NOT NULL; \
         -- to write: what Post.total is computed from, in place of the …\n\n\
         -- down\nALTER TABLE post DROP COLUMN total;\n"
    );
    assert_eq!(
        files[3],
        "-- reads every row of post, which no one reads nor writes meanwhile\n\
         ALTER TABLE post ADD COLUMN share integer GENERATED ALWAYS AS (…) VIRTUAL NOT NULL; \
         -- to write: what Post.share is computed from, in place of the …\n\n\
         -- down\nALTER TABLE post DROP COLUMN share;\n"
    );
    let rare = "ALTER TABLE post ADD COLUMN rare integer GENERATED ALWAYS AS (…) VIRTUAL;";
    assert!(files[4].starts_with(rare), "{}", files[4]);
}

/// The boot refuses it, and which of the two is meant is the developer's to say.
#[tokio::test]
async fn a_computed_column_its_table_keeps_otherwise_is_left_to_the_developer() {
    #[entity]
    struct Post {
        id: Uuid,
        #[column(generated)]
        long: i32,
        #[column(generated = virtual)]
        wide: i32,
    }
    let says = "nothing drafted: say on the field whether its table keeps it";
    let mut bench = Bench::new(
        "CREATE TABLE post (id uuid PRIMARY KEY, \
         long integer GENERATED ALWAYS AS (1) VIRTUAL NOT NULL, \
         wide integer GENERATED ALWAYS AS (2) STORED NOT NULL);",
    )
    .await;
    let (files, said) = bench.drawn(&[Post::info()]).await;
    assert!(files.is_empty(), "{said:?}");
    let starts = said.iter().zip(["Post.long: ", "Post.wide: "]);
    assert_eq!(said.len(), 2, "{said:?}");
    for (line, field) in starts {
        assert!(line.starts_with(field) && line.contains(says), "{line}");
    }
}

#[tokio::test]
async fn what_may_be_null_is_what_its_field_says() {
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        body: Option<String>,
        city: String,
    }
    let files = Change {
        said: &[
            "Note.body: the column takes no null, and the field is an Option: a `None` is \
             refused; may be null from now on. A release whose field is no Option refuses to \
             start on it: --keep note.body leaves it so",
            "Note.city: the column may be null, and the field is no Option; made never null",
        ],
        first: Some(("23502", "UPDATE note SET city = 'Paris'")),
        ..Change::of::<Note>(
            "CREATE TABLE note (id uuid PRIMARY KEY, body text NOT NULL, city text);",
            "INSERT INTO note VALUES (gen_random_uuid(), 'a', NULL);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files[0],
        "-- a release still running whose field is no Option refuses to start on it\n\
         ALTER TABLE note ALTER COLUMN body DROP NOT NULL;\n\n\
         -- from the moment this is applied, a release still running that says nothing of city is \
         refused its inserts, and its updates of a row whose city is null\n\
         ALTER TABLE note ADD CONSTRAINT note_city_not_null NOT NULL city NOT VALID;\n\n\
         -- down\n\
         ALTER TABLE note ALTER COLUMN city DROP NOT NULL;\n\n\
         -- reads every row of note, which no one reads nor writes meanwhile\n\
         -- fails if a row still has a null body; nothing is changed\n\
         ALTER TABLE note ALTER COLUMN body SET NOT NULL;\n"
    );
}

/// What another entity of the table leaves to it, `color`, keeps its default.
/// A constraint no migration has validated yet holds what is written, and is not made again.
#[tokio::test]
async fn a_column_held_and_not_checked_yet_is_checked() {
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        body: String,
    }
    let files = Change {
        said: &["Note.body: the column may be null, and the field is no Option; made never null"],
        // The constraint leaves with the file that added it.
        undone: false,
        ..Change::of::<Note>(
            "CREATE TABLE note (id uuid PRIMARY KEY, body text);
             ALTER TABLE note ADD CONSTRAINT body_held NOT NULL body NOT VALID;",
            "INSERT INTO note VALUES (gen_random_uuid(), 'a');",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 1, "{files:#?}");
    let checked = "ALTER TABLE note VALIDATE CONSTRAINT body_held;";
    assert!(files[0].contains(checked), "{}", files[0]);
}

#[tokio::test]
async fn a_default_no_field_leaves_to_its_table_goes() {
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        body: Option<String>,
        word: Option<String>,
        color: Option<String>,
    }
    #[entity(table = "note")]
    struct Painted {
        id: Uuid,
        #[column(default)]
        color: Option<String>,
    }
    let files = Change {
        entities: vec![Note::info(), Painted::info()],
        said: &[
            "Note.body: the column has a default, and a `None` writes a null over it: mark the \
             field `#[column(default)]` to leave it to the table; its default is dropped",
            "Note.word: the column has a default, and a `None` writes a null over it: mark the \
             field `#[column(default)]` to leave it to the table; nothing drafted: the default is \
             that of its domain",
        ],
        ..Change::of::<Note>(
            "CREATE DOMAIN word AS text DEFAULT 'a';
             CREATE TABLE note (id uuid PRIMARY KEY, body text DEFAULT 'it''s', word word, \
                 color text DEFAULT 'red');",
            "INSERT INTO note VALUES (gen_random_uuid());",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- a release still running that leaves body to the table writes a null from the moment \
             this is applied\n\
             ALTER TABLE note ALTER COLUMN body DROP DEFAULT;\n\n\
             -- down\n\
             ALTER TABLE note ALTER COLUMN body SET DEFAULT 'it''s';\n"
        ]
    );
}

/// The child has the column the moment its parent does, by a statement that names the parent alone.
#[tokio::test]
async fn a_table_that_inherits_what_another_is_given_is_not_given_it_again() {
    #[entity(table = "paper")]
    struct Paper {
        id: Uuid,
        title: Option<String>,
    }
    #[entity(table = "report")]
    struct Report {
        id: Uuid,
        title: Option<String>,
    }
    let files = Change {
        entities: vec![Paper::info(), Report::info()],
        said: &[r#"Paper.title: no column "title"; added as text, may be null"#],
        ..Change::of::<Paper>(
            "CREATE TABLE paper (id uuid PRIMARY KEY);
             CREATE TABLE report (PRIMARY KEY (id)) INHERITS (paper);",
            "",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 1, "{files:#?}");
}

/// An index built outside a transaction leaves no trace of what a trigger of the database's did.
#[tokio::test]
async fn what_a_trigger_changes_behind_an_index_is_found_before_the_draft_ends() {
    #[entity(table = "leaf")]
    struct Leaf {
        id: Uuid,
        body: Option<String>,
    }
    #[entity(table = "tree")]
    struct Tree {
        id: Uuid,
        #[column(index)]
        name: String,
    }
    let mut bench = Bench::new(
        "CREATE TABLE leaf (id uuid PRIMARY KEY, body text);
         CREATE TABLE tree (id uuid PRIMARY KEY, name text NOT NULL);
         CREATE FUNCTION fall() RETURNS event_trigger LANGUAGE plpgsql AS $$
         BEGIN ALTER TABLE leaf DROP COLUMN IF EXISTS body; END $$;
         CREATE EVENT TRIGGER fall ON ddl_command_end WHEN TAG IN ('CREATE INDEX')
             EXECUTE FUNCTION fall();",
    )
    .await;
    let (_, said) = bench.drawn(&[Leaf::info(), Tree::info()]).await;
    assert_eq!(
        said,
        [
            "Tree.name: no index on (name); built",
            r#"Leaf.body: no column "body"; added as text, may be null"#,
        ]
    );
}

/// No default of an integer is one of a boolean.
#[tokio::test]
async fn a_default_leaves_or_is_said_again_before_its_column_takes_another_type() {
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        seen: Option<bool>,
        #[column(default = true)]
        read: bool,
    }
    let files = Change {
        said: &[
            "Note.seen: the column has a default, and a `None` writes a null over it: mark the \
             field `#[column(default)]` to leave it to the table; its default is dropped",
            "Note.seen: the column is integer, and the field reads boolean; to write: by itself, a \
             value may change; no `down` passes it",
            "Note.read: the column is integer, and the field reads boolean; to write: by itself, a \
             value may change; no `down` passes it",
        ],
        written: &[
            ("-- ALTER TABLE note", "ALTER TABLE note"),
            ("--     ALTER", "    ALTER"),
        ],
        undone: false,
        ..Change::of::<Note>(
            "CREATE TABLE note (id uuid PRIMARY KEY, seen integer DEFAULT 1, \
             read integer NOT NULL DEFAULT 0);",
            "INSERT INTO note VALUES (gen_random_uuid());",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 3, "{files:#?}");
    assert!(
        files[2].starts_with(
            "-- to write: how each integer becomes boolean. By itself, a value may change\n\
             -- rewrites every row of note, which no one reads nor writes meanwhile\n\
             -- a release still running that reads note.read as integer fails from the moment this \
             is applied\n\
             -- ALTER TABLE note\n\
             --     ALTER COLUMN read DROP DEFAULT,\n\
             --     ALTER COLUMN read TYPE boolean USING read::boolean,\n\
             --     ALTER COLUMN read SET DEFAULT true;\n"
        ),
        "{}",
        files[2]
    );
}

/// `kept` and `noted` have theirs already, printed by the server otherwise than the field says it.
#[tokio::test]
async fn the_default_of_a_column_that_stands_follows_its_constant() {
    #[column_enum(type = "state")]
    enum State {
        Draft,
        Published,
    }
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        #[column(default = State::Published)]
        state: State,
        #[column(default = 5)]
        rank: i32,
        #[column(default = -1)]
        kept: i64,
        #[column(default = "it's a \\ note")]
        noted: String,
        #[column(default = "x")]
        code: String,
    }
    let files = Change {
        said: &[
            "Note.state: its default is 'draft', and the field says 'published'; changed",
            "Note.rank: it has no default, and the field says 5; added",
            "Note.code: its default is upper('x'::text), and the field says 'x'; changed",
        ],
        ..Change::of::<Note>(
            "CREATE TYPE state AS ENUM ('draft', 'published');
             CREATE TABLE note (id uuid PRIMARY KEY, state state NOT NULL DEFAULT 'draft', \
             rank integer NOT NULL, kept bigint NOT NULL DEFAULT -1, \
             noted text NOT NULL DEFAULT E'it''s a \\\\ note', \
             code varchar(8) NOT NULL DEFAULT upper('x'));",
            "INSERT INTO note VALUES (gen_random_uuid(), DEFAULT, 1);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "ALTER TABLE note ALTER COLUMN state SET DEFAULT 'published';\n\n\
          ALTER TABLE note ALTER COLUMN rank SET DEFAULT 5;\n\n\
          ALTER TABLE note ALTER COLUMN code SET DEFAULT 'x';\n\n\
          -- down\n\
          ALTER TABLE note ALTER COLUMN code SET DEFAULT upper('x'::text);\n\n\
          ALTER TABLE note ALTER COLUMN rank DROP DEFAULT;\n\n\
          ALTER TABLE note ALTER COLUMN state SET DEFAULT 'draft';\n"
        ]
    );
}

#[tokio::test]
async fn a_serial_key_made_larger_takes_its_sequence_along() {
    #[entity(table = "part")]
    struct Part {
        #[column(key, default)]
        id: i64,
        large: i16,
    }
    let files = Change {
        said: &[
            "Part.id: the column is integer, and the field reads bigint; made bigint",
            "Part.large: the column is integer, and the field reads smallint; made smallint, \
             where every value fits",
        ],
        first: Some(("22003", "UPDATE part SET large = 7")),
        holds: "(SELECT max_value = 9223372036854775807 FROM pg_sequences \
                WHERE sequencename = 'part_id_seq') AND (SELECT large = 7 FROM part)",
        ..Change::of::<Part>(
            "CREATE TABLE part (id serial PRIMARY KEY, large integer NOT NULL);",
            "INSERT INTO part (large) VALUES (40000);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files[0],
        "-- rewrites every row of part, which no one reads nor writes meanwhile\n\
         -- a release still running that reads part.id as integer fails from the moment this is \
         applied\n\
         ALTER TABLE part ALTER COLUMN id TYPE bigint;\n\
         ALTER SEQUENCE part_id_seq AS bigint;\n\n\
         -- down\n\
         -- rewrites every row of part, which no one reads nor writes meanwhile\n\
         -- fails if a value does not fit; nothing is changed\n\
         ALTER SEQUENCE part_id_seq AS integer;\n\
         ALTER TABLE part ALTER COLUMN id TYPE integer;\n"
    );
}

/// A size its field says is no reason to leave the domain, and another type is one.
#[tokio::test]
async fn a_column_that_leaves_its_domain_for_another_type_says_what_leaves_it() {
    #[entity(table = "part")]
    struct Part {
        id: Uuid,
        rank: i64,
    }
    let files = Change {
        said: &["Part.rank: the column is integer, and the field reads bigint; made bigint"],
        ..Change::of::<Part>(
            "CREATE DOMAIN positive AS integer DEFAULT 1 CHECK (value > 0);
             CREATE TABLE part (id uuid PRIMARY KEY, rank positive NOT NULL);",
            "INSERT INTO part VALUES (gen_random_uuid());",
        )
    }
    .drafted()
    .await;
    let leaves = "\n-- the checks and the default of its domain leave it\nALTER TABLE part ";
    assert!(files[0].contains(leaves), "{}", files[0]);
}

/// Postgres reads a table whole, and lets no one read it, for a key whose column changes type.
#[tokio::test]
async fn what_a_foreign_key_joins_changes_type_in_one_file_and_is_checked_in_the_next() {
    #[entity(table = "team")]
    struct Team {
        id: i64,
        parent_id: Option<i64>,
        parent: BelongsTo<Team>,
        name: Option<String>,
    }
    #[entity(table = "event")]
    struct Event {
        id: i64,
        team_id: i64,
        team: BelongsTo<Team>,
    }
    let files = Change {
        entities: vec![Event::info(), Team::info()],
        said: &[
            r#"Team.name: no column "name"; added as text, may be null"#,
            "Event.team_id: the column is integer, and the field reads bigint; made bigint, \
                 and team.id with it, and team.parent_id with it; the keys that join them are \
                 checked again by themselves",
        ],
        holds: "(SELECT count(*) = 3 AND bool_and(convalidated) FROM pg_constraint \
                WHERE contype = 'f') AND (SELECT count(*) = 1 FROM event)",
        ..Change::of::<Team>(
            "CREATE TABLE team (id integer GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
                 parent_id integer REFERENCES team ON DELETE RESTRICT);
             CREATE INDEX team_parent_id_idx ON team (parent_id);
             CREATE TABLE event (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
                 team_id integer NOT NULL REFERENCES team ON DELETE RESTRICT);
             CREATE INDEX event_team_id_idx ON event (team_id);
             CREATE TABLE log (team_id integer REFERENCES team DEFERRABLE);",
            "INSERT INTO team DEFAULT VALUES; INSERT INTO event (team_id) VALUES (1); \
             INSERT INTO log VALUES (1);",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 5, "{files:#?}");
    let (up, down) = files[1].split_once("\n-- down\n").expect("a way down");
    let held = "-- no one reads nor writes event, log, team while this is applied: each key that \
                joins them is dropped, and added back\n";
    assert!(up.starts_with(held), "{up}");
    let statements = |lines: &str| {
        let lines = lines.lines().filter(|line| !line.starts_with("--"));
        lines.map(|line| format!("{line}\n")).collect::<String>()
    };
    assert_eq!(
        statements(up),
        "ALTER TABLE event DROP CONSTRAINT event_team_id_fkey;
ALTER TABLE log DROP CONSTRAINT log_team_id_fkey;
ALTER TABLE team DROP CONSTRAINT team_parent_id_fkey;
ALTER TABLE event ALTER COLUMN team_id TYPE bigint;
ALTER TABLE team
    ALTER COLUMN id TYPE bigint,
    ALTER COLUMN parent_id TYPE bigint;
ALTER TABLE event ADD CONSTRAINT event_team_id_fkey FOREIGN KEY (team_id) REFERENCES team(id) ON DELETE RESTRICT NOT VALID;
ALTER TABLE log ADD CONSTRAINT log_team_id_fkey FOREIGN KEY (team_id) REFERENCES team(id) DEFERRABLE NOT VALID;
ALTER TABLE team ADD CONSTRAINT team_parent_id_fkey FOREIGN KEY (parent_id) REFERENCES team(id) ON DELETE RESTRICT NOT VALID;
"
    );
    assert!(down.contains(held), "{down}");
    assert!(down.contains("-- reads every row of log, which"), "{down}");
    let checked = "-- reads every row of event, which is read and written meanwhile\n\
                   -- fails if a row points at nothing; nothing is changed\n\
                   ALTER TABLE event VALIDATE CONSTRAINT event_team_id_fkey;\n";
    assert!(files[2].starts_with(checked), "{}", files[2]);
}

/// A view holds `team.id` to its type: neither column changes, and one file says why.
#[tokio::test]
async fn what_a_foreign_key_joins_is_left_to_write_once() {
    #[entity(table = "team")]
    struct Team {
        id: i64,
    }
    #[entity(table = "event")]
    struct Event {
        id: i64,
        team_id: i64,
        team: BelongsTo<Team>,
    }
    let mut bench = Bench::new(
        "CREATE TABLE team (id integer GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY);
         CREATE TABLE event (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
             team_id integer NOT NULL REFERENCES team ON DELETE RESTRICT);
         CREATE INDEX event_team_id_idx ON event (team_id);
         CREATE VIEW teams AS SELECT id FROM team;",
    )
    .await;
    let entities = [Event::info(), Team::info()];
    let (files, said) = bench.drawn(&entities).await;
    let left = "Event.team_id: the column is integer, and the field reads bigint; to write: \
                Postgres refuses it as drafted";
    assert_eq!(said, [left]);
    assert_eq!(files.len(), 1, "{files:#?}");
}

#[tokio::test]
async fn a_text_becomes_a_type_that_refuses_what_does_not_fit() {
    #[column_enum(type = "state")]
    enum State {
        Draft,
        #[column(name = "in-review")]
        InReview,
    }
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        subject: Uuid,
        state: State,
    }
    let files = Change {
        said: &[
            "Sheet.subject: the column is text, and the field reads uuid; made uuid, where every \
             value fits",
            r#"Sheet.state: the column is text, and the field reads "state"; made state, where every value fits"#,
        ],
        first: Some((
            "22P02",
            "UPDATE sheet SET subject = '00000000-0000-0000-0000-000000000042'",
        )),
        holds: "(SELECT count(*) = 1 FROM sheet WHERE state = 'in-review')",
        ..Change::of::<Sheet>(
            "CREATE TABLE sheet (id uuid PRIMARY KEY, subject text NOT NULL, \
             state text NOT NULL DEFAULT 'draft');",
            "INSERT INTO sheet VALUES (gen_random_uuid(), 'nobody', 'in-review');",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files[2],
        "-- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         -- fails if a value does not fit; nothing is changed\n\
         -- a release still running that reads sheet.state as text fails from the moment this is \
         applied\n\
         ALTER TABLE sheet\n    ALTER COLUMN state DROP DEFAULT,\n    \
         ALTER COLUMN state TYPE state USING state::state,\n    \
         ALTER COLUMN state SET DEFAULT 'draft';\n\n\
         -- down\n\
         -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         ALTER TABLE sheet\n    ALTER COLUMN state DROP DEFAULT,\n    \
         ALTER COLUMN state TYPE text,\n    \
         ALTER COLUMN state SET DEFAULT 'draft';\n"
    );
}

/// `state` is undone by a length that a label meets or refuses, and `code` is a text already.
#[tokio::test]
async fn a_text_of_a_length_is_undone_to_that_length() {
    #[column_enum(type = "state")]
    enum State {
        Draft,
        Published,
    }
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        state: State,
        code: Option<Uuid>,
    }
    let files = Change {
        said: &[
            r#"Sheet.state: the column is varchar, and the field reads "state"; made state, where every value fits"#,
            "Sheet.code: the column is varchar, and the field reads uuid; made uuid, where every \
             value fits",
        ],
        ..Change::of::<Sheet>(
            "CREATE TABLE sheet (id uuid PRIMARY KEY, state varchar(20) NOT NULL, code varchar);",
            "INSERT INTO sheet VALUES (gen_random_uuid(), 'published');",
        )
    }
    .drafted()
    .await;
    let downs = files.iter().filter_map(|sql| sql.split_once("-- down\n"));
    assert_eq!(
        downs.map(|(_, down)| down).collect::<Vec<_>>(),
        [
            "DROP TYPE state;\n",
            "-- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
             -- fails if a value does not fit; nothing is changed\n\
             ALTER TABLE sheet ALTER COLUMN state TYPE character varying(20);\n",
            "-- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
             ALTER TABLE sheet ALTER COLUMN code TYPE character varying;\n",
        ]
    );
}

#[tokio::test]
async fn a_column_is_made_the_size_its_field_says() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        #[column(length = 16)]
        name: String,
        #[column(length = 4)]
        code: String,
        #[column(length = 9)]
        note: String,
        #[column(precision = 12, scale = 2)]
        price: Decimal,
        #[column(precision = 10, scale = 1)]
        rate: Decimal,
        #[column(length = 4)]
        padded: String,
    }
    let files = Change {
        said: &[
            "Article.name: the column is varchar(8), and the field says varchar(16); made \
             varchar(16)",
            "Article.code: the column is varchar(8), and the field says varchar(4); made \
             varchar(4), where every value fits",
            "Article.note: the column has no bound, and the field says varchar(9); made \
             varchar(9), where every value fits",
            "Article.price: the column is numeric(10,2), and the field says numeric(12,2); made \
             numeric(12,2)",
            "Article.rate: the column is numeric(10,2), and the field says numeric(10,1); to \
             write: by itself, its last places are rounded",
            "Article.padded: the column is character, and the field reads text; made varchar(4): \
             a space at its end was ignored, and no longer is",
        ],
        written: &[("-- ALTER TABLE", "ALTER TABLE")],
        first: Some(("22001", "UPDATE article SET code = 'abc  '")),
        holds: "(SELECT name = 'a name' AND code = 'abc ' AND note = 'a note' AND price = 1.25 \
                AND rate = 1.3 FROM article)",
        ..Change::of::<Article>(
            "CREATE TABLE article (id uuid PRIMARY KEY, name varchar(8) NOT NULL, \
             code varchar(8) NOT NULL, note text NOT NULL, price numeric(10,2) NOT NULL, \
             rate numeric(10,2) NOT NULL, padded char(8) NOT NULL);",
            "INSERT INTO article VALUES \
             (gen_random_uuid(), 'a name', 'longer', 'a note', 1.25, 1.25, 'pad');",
        )
    }
    .drafted()
    .await;
    let rewrites = "-- rewrites every row of article, which no one reads nor writes meanwhile\n";
    let fits = "-- fails if a value does not fit; nothing is changed\n";
    let cut = "-- the spaces a text ends with, past its length, are cut\n";
    let made =
        |column: &str, to: &str| format!("ALTER TABLE article ALTER COLUMN {column} TYPE {to};\n");
    assert_eq!(
        files,
        [
            format!(
                "{}\n-- down\n{rewrites}{fits}{cut}{}",
                made("name", "varchar(16)"),
                made("name", "character varying(8)")
            ),
            format!(
                "{rewrites}{fits}{cut}{}\n-- down\n{}",
                made("code", "varchar(4)"),
                made("code", "character varying(8)")
            ),
            format!(
                "{rewrites}{fits}{cut}{}\n-- down\n{}",
                made("note", "varchar(9)"),
                made("note", "text")
            ),
            format!(
                "{}\n-- down\n{rewrites}{fits}{}",
                made("price", "numeric(12,2)"),
                made("price", "numeric(10,2)")
            ),
            format!(
                "-- to write: how each numeric(10,2) becomes numeric(10,1). By itself, its last \
                 places are rounded\n{rewrites}-- a release still running has what it writes to \
                 article.rate past those places rounded, in silence\n\
                 -- ALTER TABLE article ALTER COLUMN rate TYPE numeric(10,1) \
                 USING rate::numeric(10,1);\n\n-- down\n{rewrites}{fits}{}",
                made("rate", "numeric(10,2)")
            ),
            format!(
                "{rewrites}{fits}{cut}-- a release still running that reads article.padded as \
                 character(8) fails from the moment this is applied\n{}\n-- down\n{rewrites}{fits}{}",
                made("padded", "varchar(4)"),
                made("padded", "character(8)")
            ),
        ]
    );
}

/// `kept` says which file each table and each index was in.
#[tokio::test]
async fn a_column_that_grows_leaves_its_rows_its_indexes_and_its_keys_where_they_are() {
    #[entity(table = "publisher")]
    struct Publisher {
        id: i64,
        #[column(unique, length = 16)]
        code: String,
    }
    #[entity(table = "coupon")]
    struct Coupon {
        id: i64,
        #[column(length = 12)]
        publisher_code: String,
        #[relation(key = publisher_code, to = code)]
        publisher: BelongsTo<Publisher>,
    }
    let files = Change {
        entities: vec![Coupon::info(), Publisher::info()],
        said: &[
            "Coupon.publisher_code: the column is varchar(8), and the field says varchar(12); \
             made varchar(12)",
            "Publisher.code: the column is varchar(8), and the field says varchar(16); made \
             varchar(16)",
        ],
        holds: "(SELECT bool_and(c.relfilenode = k.relfilenode) FROM kept k JOIN pg_class c \
                USING (relname)) AND (SELECT count(*) = 1 AND bool_and(convalidated) \
                FROM pg_constraint WHERE contype = 'f')",
        undone: false,
        ..Change::of::<Publisher>(
            "CREATE TABLE publisher (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
                 code varchar(8) NOT NULL UNIQUE);
             CREATE TABLE coupon (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
                 publisher_code varchar(8) NOT NULL REFERENCES publisher (code) \
                 ON DELETE RESTRICT);
             CREATE INDEX coupon_publisher_code_idx ON coupon (publisher_code);",
            "INSERT INTO publisher (code) VALUES ('a'); \
             INSERT INTO coupon (publisher_code) VALUES ('a'); \
             CREATE TABLE kept AS SELECT relname, relfilenode FROM pg_class \
             WHERE relname ~ '^(publisher|coupon)' AND relkind IN ('r', 'i');",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 2, "{files:#?}");
    let whole = files.concat();
    assert!(!whole.contains("CONSTRAINT"), "{whole}");
}

/// An index with a condition or an expression, or a check, is made again from every row.
#[tokio::test]
async fn a_column_that_grows_says_what_reads_the_whole_table_for_it() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        #[column(unique, length = 16)]
        code: String,
        #[column(length = 16)]
        name: String,
        #[column(length = 16)]
        city: String,
        // The longest the server takes.
        #[column(index, length = 10_485_760)]
        note: String,
        deleted_at: Option<Timestamp>,
    }
    let mut bench = Bench::new(
        "CREATE TABLE article (id uuid PRIMARY KEY, code varchar(8) NOT NULL, \
             name varchar(8) NOT NULL, city varchar(8) NOT NULL CHECK (city <> ''), \
             note varchar(8) NOT NULL, deleted_at timestamptz);
         CREATE UNIQUE INDEX article_code_live_key ON article (code) WHERE deleted_at IS NULL;
         CREATE INDEX article_lower_idx ON article (lower(name));
         CREATE INDEX article_note_idx ON article (note);",
    )
    .await;
    let (files, _) = bench.drawn(&[Article::info()]).await;
    let ups = files.iter().map(|file| file.sql.lines().next());
    let reads = "-- reads every row of article, which no one reads nor writes meanwhile";
    assert_eq!(
        ups.collect::<Vec<_>>(),
        [
            Some(reads),
            Some(reads),
            Some(reads),
            Some("ALTER TABLE article ALTER COLUMN note TYPE varchar(10485760);"),
        ]
    );
}

/// Its checks and its default are its domain's too, and would leave with it.
#[tokio::test]
async fn a_column_of_a_domain_is_left_its_size() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        #[column(length = 16)]
        code: String,
        #[column(precision = 12, scale = 4)]
        price: Decimal,
        #[column(length = 16)]
        tag: String,
    }
    let left = "nothing drafted: the size is that of its domain";
    let bench = Bench::new(
        "CREATE DOMAIN code AS varchar(8) DEFAULT 'none' CHECK (value ~ '^[a-z]+$');
         CREATE DOMAIN price AS numeric(10,2);
         CREATE DOMAIN tag AS text CHECK (value <> '');
         CREATE TABLE article (id uuid PRIMARY KEY, code code NOT NULL, price price NOT NULL, \
             tag tag NOT NULL);",
    );
    let (files, said) = bench.await.drawn(&[Article::info()]).await;
    assert_eq!(files, []);
    assert_eq!(
        said,
        [
            format!(
                "Article.code: the column is varchar(8), and the field says varchar(16); {left}"
            ),
            format!(
                "Article.price: the column is numeric(10,2), and the field says numeric(12,4): \
                 what it is given past that would be rounded in silence; {left}"
            ),
            format!("Article.tag: the column has no bound, and the field says varchar(16); {left}"),
        ]
    );
}

/// Postgres casts the value that stands, where a new row has its own computed.
#[tokio::test]
async fn a_column_the_database_computes_is_computed_again_at_its_new_size() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        price: Decimal,
        #[column(generated, precision = 12, scale = 4)]
        exact: Option<Decimal>,
        #[column(generated, precision = 10, scale = 1)]
        round: Option<Decimal>,
        #[column(generated, precision = 12, scale = 2)]
        large: Option<Decimal>,
        #[column(generated = virtual, precision = 12, scale = 4)]
        unstored: Option<Decimal>,
    }
    let files = Change {
        said: &[
            "Article.exact: the column is numeric(10,2), and the field says numeric(12,4); made \
             numeric(12,4)",
            "Article.round: the column is numeric(10,2), and the field says numeric(10,1); made \
             numeric(10,1), where every value fits",
            "Article.large: the column is numeric(10,2), and the field says numeric(12,2); made \
             numeric(12,2)",
            "Article.unstored: the column is numeric(10,2), and the field says numeric(12,4); \
             made numeric(12,4)",
        ],
        holds: "(SELECT exact = 1.3717 AND round = 1.4 AND large = 1.37 AND unstored = 1.3717 \
                FROM article)",
        ..Change::of::<Article>(
            "CREATE TABLE article (id uuid PRIMARY KEY, price numeric NOT NULL, \
             exact numeric(10,2) GENERATED ALWAYS AS (price) STORED, \
             round numeric(10,2) GENERATED ALWAYS AS (price) STORED, \
             large numeric(10,2) GENERATED ALWAYS AS (price) STORED CHECK (large < 9), \
             unstored numeric(10,2) GENERATED ALWAYS AS (price) VIRTUAL);",
            "INSERT INTO article VALUES (gen_random_uuid(), 1.3717);",
        )
    }
    .drafted()
    .await;
    let rewrites = "-- rewrites every row of article, which no one reads nor writes meanwhile\n";
    let fits = "-- fails if a value does not fit; nothing is changed\n";
    let made = |column: &str, to: &str| {
        format!(
            "ALTER TABLE article ALTER COLUMN {column} TYPE {to};\n\
             ALTER TABLE article ALTER COLUMN {column} SET EXPRESSION AS (price);\n"
        )
    };
    assert_eq!(
        files,
        [
            format!(
                "{rewrites}{}\n-- down\n{rewrites}{fits}{}",
                made("exact", "numeric(12,4)"),
                made("exact", "numeric(10,2)")
            ),
            format!(
                "{rewrites}{fits}{}\n-- down\n{rewrites}{fits}{}",
                made("round", "numeric(10,1)"),
                made("round", "numeric(10,2)")
            ),
            format!(
                "-- reads every row of article, which no one reads nor writes meanwhile\n\
                 ALTER TABLE article ALTER COLUMN large TYPE numeric(12,2);\n\n\
                 -- down\n{rewrites}{fits}{}",
                made("large", "numeric(10,2)")
            ),
            format!(
                "ALTER TABLE article ALTER COLUMN unstored TYPE numeric(12,4);\n\n\
                 -- down\n{fits}ALTER TABLE article ALTER COLUMN unstored TYPE numeric(10,2);\n"
            ),
        ]
    );
}

/// More places are written again and undone by no one; one its field does not say is left.
#[tokio::test]
async fn a_column_that_rounds_is_given_the_places_its_field_says_and_none_it_does_not() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        #[column(precision = 12, scale = 4)]
        price: Decimal,
        rate: Decimal,
        code: String,
    }
    let files = Change {
        said: &[
            "Article.price: the column is numeric(10,2), and the field says numeric(12,4): what \
             it is given past that would be rounded in silence; made numeric(12,4); no `down` \
             passes it",
            "Article.rate: the column is numeric(10,2), and the field does not say so: what it is \
             given past that would be rounded in silence. Write `#[column(precision = 10, scale = \
             2)]`, or widen the column; nothing drafted",
        ],
        undone: false,
        ..Change::of::<Article>(
            "CREATE TABLE article (id uuid PRIMARY KEY, price numeric(10,2) NOT NULL, \
             rate numeric(10,2) NOT NULL, code varchar(8) NOT NULL);",
            "INSERT INTO article VALUES (gen_random_uuid(), 1.25, 1.25, 'a');",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- rewrites every row of article, which no one reads nor writes meanwhile\n\
             ALTER TABLE article ALTER COLUMN price TYPE numeric(12,4);\n\n\
             -- cannot be undone: from numeric(12,4) to numeric(10,2), its last places are rounded\n"
        ]
    );
}

#[tokio::test]
async fn an_enum_becomes_another_or_a_text() {
    #[column_enum(type = "grade")]
    enum Grade {
        Low,
        High,
        Top,
    }
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        grade: Grade,
        past: Vec<Grade>,
        state: String,
    }
    Change {
        said: &[
            r#"Sheet.grade: the column is "public"."level", and the field reads "grade"; made grade, where every value fits"#,
            r#"Sheet.past: the column is "public"."level"[], and the field reads "grade"[]; made grade[], where every value fits"#,
            r#"Sheet.state: the column is "public"."state", and the field reads text; made text"#,
        ],
        holds: "(SELECT grade = 'high' AND past = '{low}' AND state = 'draft' FROM sheet)",
        ..Change::of::<Sheet>(
            "CREATE TYPE level AS ENUM ('low', 'high');
             CREATE TYPE state AS ENUM ('draft');
             CREATE TABLE sheet (id uuid PRIMARY KEY, grade level NOT NULL DEFAULT 'low', \
             past level[] NOT NULL DEFAULT '{}', state state NOT NULL DEFAULT 'draft');",
            "INSERT INTO sheet VALUES (gen_random_uuid(), 'high', '{low}');",
        )
    }
    .drafted()
    .await;
}

#[tokio::test]
async fn a_text_that_compares_otherwise_is_made_a_plain_one() {
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        folded: String,
        ruled: String,
    }
    let files = Change {
        said: &[
            "Sheet.folded: the column is public.citext, and the field reads text; made text: \
             `Ann` and `ann` were equal, and no longer are",
            "Sheet.ruled: the column is text under the nondeterministic collation folding, and \
             the field reads text; made text: two its collation found equal no longer are",
        ],
        holds: "(SELECT folded <> 'a' AND ruled <> 'b' FROM sheet)",
        ..Change::of::<Sheet>(
            "CREATE EXTENSION IF NOT EXISTS citext;
             CREATE COLLATION folding (provider = icu, locale = 'und-u-ks-level2', \
             deterministic = false);
             CREATE TABLE sheet (id uuid PRIMARY KEY, folded citext NOT NULL UNIQUE, \
             ruled text COLLATE folding NOT NULL);",
            "INSERT INTO sheet VALUES (gen_random_uuid(), 'A', 'B');",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- builds each index on folded again, and no one reads nor writes sheet meanwhile\n\
             -- a release still running that reads sheet.folded as citext fails from the moment \
             this is applied\n\
             ALTER TABLE sheet ALTER COLUMN folded TYPE text;\n\n\
             -- down\n\
             -- builds each index on folded again, and no one reads nor writes sheet meanwhile\n\
             -- fails if a unique index on folded finds two rows equal again; nothing is changed\n\
             ALTER TABLE sheet ALTER COLUMN folded TYPE citext;\n",
            "-- a release still running that reads sheet.ruled as text COLLATE folding fails from \
             the moment this is applied\n\
             ALTER TABLE sheet ALTER COLUMN ruled TYPE text;\n\n\
             -- down\n\
             ALTER TABLE sheet ALTER COLUMN ruled TYPE text COLLATE folding;\n",
        ]
    );
}

/// Neither a plain change nor its undoing writes the table: what holds the values does.
#[tokio::test]
async fn what_a_check_never_validated_and_a_domain_are_held_to_is_said() {
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        #[column(length = 16)]
        code: String,
        tag: String,
    }
    let files = Change {
        said: &[
            "Sheet.code: the column is varchar(8), and the field says varchar(16); made \
             varchar(16)",
            "Sheet.tag: the column is public.citext, and the field reads text; made text: \
             `Ann` and `ann` were equal, and no longer are",
        ],
        ..Change::of::<Sheet>(
            "CREATE EXTENSION IF NOT EXISTS citext;
             CREATE DOMAIN filled AS citext CHECK (value <> '');
             CREATE DOMAIN tag AS filled;
             CREATE TABLE sheet (id uuid PRIMARY KEY, code varchar(8) NOT NULL, tag tag NOT NULL);
             INSERT INTO sheet VALUES (gen_random_uuid(), '', 'a');
             ALTER TABLE sheet ADD CONSTRAINT coded CHECK (code <> '') NOT VALID;",
            "SELECT 1;",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "ALTER TABLE sheet ALTER COLUMN code TYPE varchar(16);\n\n\
             -- down\n\
             -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
             -- fails if a value does not fit; nothing is changed\n\
             -- the spaces a text ends with, past its length, are cut\n\
             ALTER TABLE sheet ALTER COLUMN code TYPE character varying(8);\n",
            "-- a release still running that reads sheet.tag as tag fails from the moment this is \
             applied\n\
             -- the checks and the default of its domain leave it\n\
             ALTER TABLE sheet ALTER COLUMN tag TYPE text;\n\n\
             -- down\n\
             -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
             -- fails if a value does not pass the checks of its domain; nothing is changed\n\
             ALTER TABLE sheet ALTER COLUMN tag TYPE tag;\n",
        ]
    );
}

#[tokio::test]
async fn a_change_that_would_alter_a_value_is_the_developers_to_write() {
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        code: i32,
        at: Timestamp,
        day: LocalDateTime,
    }
    let files = Change {
        said: &[
            "Sheet.code: the column is text, and the field reads integer; to write: by itself, \
             007 becomes 7",
            "Sheet.at: the column is timestamp, and the field reads timestamptz; to write: by \
             itself, the time zone is the session's; no `down` passes it",
            "Sheet.day: the column is date, and the field reads timestamp; made timestamp, where \
             every value fits; no `down` passes it",
        ],
        written: &[("-- ALTER TABLE", "ALTER TABLE")],
        holds: "(SELECT code = 7 AND at = '2026-01-01 00:00+00' FROM sheet)",
        undone: false,
        ..Change::of::<Sheet>(
            "CREATE TABLE sheet (id uuid PRIMARY KEY, code text NOT NULL, at timestamp NOT NULL, \
             day date NOT NULL);",
            "INSERT INTO sheet VALUES (gen_random_uuid(), '007', '2026-01-01', '2026-01-01');",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files[0],
        "-- to write: how each text becomes integer. By itself, 007 becomes 7\n\
         -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         -- a release still running that reads sheet.code as text fails from the moment this is \
         applied\n\
         -- ALTER TABLE sheet ALTER COLUMN code TYPE integer USING code::integer;\n\n\
         -- down\n\
         -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         ALTER TABLE sheet ALTER COLUMN code TYPE text;\n"
    );
}

#[tokio::test]
async fn a_label_is_added_at_the_place_of_its_variant() {
    #[column_enum(type = "stage")]
    enum Stage {
        Pending,
        Paid,
        Sent,
        Late,
    }
    #[entity(table = "purchase")]
    struct Purchase {
        id: Uuid,
        #[column(default = Stage::Late)]
        state: Stage,
        past: Vec<Stage>,
    }
    let files = Change {
        said: &[
            r#"Purchase.state: "stage" has no label "paid"; added, and "late" with it"#,
            "Purchase.state: its default is 'pending', and the field says 'late'; changed",
        ],
        holds: "(SELECT array_agg(state ORDER BY state) = '{pending,sent}' FROM purchase)",
        ..Change::of::<Purchase>(
            "CREATE TYPE stage AS ENUM ('pending', 'sent');
             CREATE TABLE purchase (id uuid PRIMARY KEY, state stage NOT NULL DEFAULT 'pending', \
             past stage[] NOT NULL DEFAULT '{}');",
            "INSERT INTO purchase VALUES (gen_random_uuid(), 'sent', '{pending}'), \
             (gen_random_uuid(), DEFAULT, DEFAULT);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "ALTER TYPE stage ADD VALUE 'paid' AFTER 'pending';\n\
             ALTER TYPE stage ADD VALUE 'late';\n\n\
             -- down\n\
             -- fails if a row still has 'paid'; nothing is changed\n\
             -- fails if a row still has 'late'; nothing is changed\n\
             ALTER TYPE stage RENAME TO stage_old;\n\
             CREATE TYPE stage AS ENUM ('pending', 'sent');\n\
             -- rewrites every row of purchase, which no one reads nor writes meanwhile\n\
             ALTER TABLE purchase\n    ALTER COLUMN state DROP DEFAULT,\n    \
             ALTER COLUMN state TYPE stage USING state::text::stage,\n    \
             ALTER COLUMN state SET DEFAULT 'pending',\n    \
             ALTER COLUMN past DROP DEFAULT,\n    \
             ALTER COLUMN past TYPE stage[] USING past::text[]::stage[],\n    \
             ALTER COLUMN past SET DEFAULT '{}';\n\
             DROP TYPE stage_old;\n",
            "ALTER TABLE purchase ALTER COLUMN state SET DEFAULT 'late';\n\n\
             -- down\n\
             ALTER TABLE purchase ALTER COLUMN state SET DEFAULT 'pending';\n",
        ]
    );
}

/// A type made again leaves a check and a partial index comparing it with the old one's labels.
#[tokio::test]
async fn a_way_down_postgres_refuses_is_left_to_write() {
    #[column_enum(type = "stage")]
    enum Stage {
        Sent,
        Late,
    }
    #[entity(table = "purchase")]
    struct Purchase {
        id: Uuid,
        state: Stage,
    }
    let files = Change {
        said: &[r#"Purchase.state: "stage" has no label "late"; added; to write: what undoes it"#],
        undone: false,
        ..Change::of::<Purchase>(
            "CREATE TYPE stage AS ENUM ('sent');
             CREATE TABLE purchase (id uuid PRIMARY KEY, state stage NOT NULL);
             CREATE INDEX purchase_sent ON purchase (id) WHERE state = 'sent';",
            "INSERT INTO purchase VALUES (gen_random_uuid(), 'sent');",
        )
    }
    .drafted()
    .await;
    let [file] = &files[..] else {
        panic!("{files:#?}");
    };
    assert!(
        file.contains("\n-- ALTER TYPE stage RENAME TO stage_old;\n"),
        "{file}"
    );
}

#[tokio::test]
async fn an_index_is_built_before_the_one_it_replaces_is_dropped() {
    #[entity(table = "note", unique(org_id, code))]
    struct Note {
        id: Uuid,
        org_id: Uuid,
        #[column(unique)]
        slug: String,
        code: String,
        #[column(index)]
        kind: String,
        deleted_at: Option<Timestamp>,
    }
    let files = Change {
        said: &[
            "Note: no unique index on (org_id, code) where deleted_at is null; built",
            "Note.slug: no unique index on (slug) where deleted_at is null; built, in place of \
             note_slug_key",
            "Note.kind: no index on (kind); built",
        ],
        first: Some(("23505", "DELETE FROM note WHERE slug = 'b'")),
        ..Change::of::<Note>(
            "CREATE TABLE note (id uuid PRIMARY KEY, org_id uuid NOT NULL, \
             slug text NOT NULL UNIQUE, code text NOT NULL, kind text NOT NULL, \
             deleted_at timestamptz);
             CREATE INDEX note_kind_lower ON note (lower(kind));",
            "INSERT INTO note SELECT gen_random_uuid(), \
             '00000000-0000-0000-0000-000000000001', slug, 'same', 'k' FROM \
             (VALUES ('a'), ('b')) v (slug);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files[2],
        "ALTER TABLE note DROP CONSTRAINT note_slug_key;\n\n\
         -- down\n\
         -- reads every row of note, which no one reads nor writes meanwhile\n\
         ALTER TABLE note ADD CONSTRAINT note_slug_key UNIQUE (slug);\n"
    );
}

#[tokio::test]
async fn a_foreign_key_holds_what_is_written_then_what_stands() {
    #[entity(table = "note")]
    struct Note {
        id: Uuid,
        org_id: Uuid,
        #[relation(on_delete = cascade)]
        org: BelongsTo<Org>,
        by_id: Option<Uuid>,
        #[relation(on_delete = set_null)]
        by: BelongsTo<Org>,
    }
    let files = Change {
        entities: vec![Note::info(), Org::info()],
        said: &[
            r#"Note.org_id: no foreign key to "org" (id) on delete cascade; added"#,
            "Note.by_id: the foreign key is on delete cascade, and the relation says set null; \
             changed",
        ],
        first: Some(("23503", "DELETE FROM note WHERE by_id IS NULL")),
        ..Change::of::<Note>(
            "CREATE TABLE org (id uuid PRIMARY KEY);
             CREATE TABLE note (id uuid PRIMARY KEY, org_id uuid NOT NULL, \
             by_id uuid REFERENCES org ON UPDATE CASCADE ON DELETE CASCADE DEFERRABLE);
             CREATE INDEX note_org ON note (org_id);
             CREATE INDEX note_by ON note (by_id);",
            "INSERT INTO org VALUES ('00000000-0000-0000-0000-000000000001');
             INSERT INTO note SELECT gen_random_uuid(), id, id FROM org;
             INSERT INTO note VALUES (gen_random_uuid(), gen_random_uuid(), NULL);",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- a row written from the moment this is applied is refused where it points at \
             nothing\n\
             ALTER TABLE note ADD CONSTRAINT note_org_id_fkey FOREIGN KEY (org_id) \
             REFERENCES org (id) ON DELETE CASCADE NOT VALID;\n\n\
             -- down\nALTER TABLE note DROP CONSTRAINT note_org_id_fkey;\n",
            "-- reads every row of note, which is read and written meanwhile\n\
             -- fails if a row points at nothing; nothing is changed\n\
             ALTER TABLE note VALIDATE CONSTRAINT note_org_id_fkey;\n\n\
             -- down\n-- nothing: the constraint leaves with the file that added it\n",
            "ALTER TABLE note DROP CONSTRAINT note_by_id_fkey, ADD CONSTRAINT note_by_id_fkey \
             FOREIGN KEY (by_id) REFERENCES org(id) ON UPDATE CASCADE ON DELETE SET NULL \
             DEFERRABLE NOT VALID;\n\n\
             -- down\n\
             -- reads every row of note, which no one writes meanwhile\n\
             ALTER TABLE note DROP CONSTRAINT note_by_id_fkey, ADD CONSTRAINT note_by_id_fkey \
             FOREIGN KEY (by_id) REFERENCES org(id) ON UPDATE CASCADE ON DELETE CASCADE \
             DEFERRABLE;\n",
            "-- reads every row of note, which is read and written meanwhile\n\
             -- fails if a row points at nothing; nothing is changed\n\
             ALTER TABLE note VALIDATE CONSTRAINT note_by_id_fkey;\n\n\
             -- down\n-- nothing: the constraint leaves with the file that added it\n",
        ]
    );
}

#[tokio::test]
async fn a_key_is_made_and_counted() {
    #[entity(table = "part")]
    struct Part {
        id: i32,
        name: String,
    }
    let files = Change {
        said: &[
            "Part.id: the column has no default, and an insert leaves it to the database; made \
             an identity",
            "Part.id: no unique index on (id); made its key",
        ],
        first: Some(("23505", "UPDATE part SET id = 8 WHERE name = 'b'")),
        holds: "(SELECT nextval(pg_get_serial_sequence('part', 'id')) = 9)",
        ..Change::of::<Part>(
            "CREATE TABLE part (id integer NOT NULL, name text NOT NULL);",
            "INSERT INTO part VALUES (7, 'a'), (7, 'b');",
        )
    }
    .drafted()
    .await;
    assert_eq!(files.len(), 2, "{files:#?}");
}

#[tokio::test]
async fn an_identity_made_no_integer_is_none_any_more() {
    #[entity(table = "part")]
    struct Part {
        id: Uuid,
    }
    let files = Change {
        said: &[
            "Part.id: the column is bigint, and the field reads uuid; to write: by itself, a value \
             may change. It is an identity no more, which takes integers alone; no `down` passes it",
        ],
        written: &[
            ("-- ALTER TABLE", "ALTER TABLE"),
            ("USING id::uuid", "USING gen_random_uuid()"),
        ],
        undone: false,
        ..Change::of::<Part>(
            "CREATE TABLE part (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);",
            "INSERT INTO part DEFAULT VALUES;",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- to write: how each bigint becomes uuid. By itself, a value may change\n\
             -- rewrites every row of part, which no one reads nor writes meanwhile\n\
             -- a release still running that reads part.id as bigint fails from the moment this is \
             applied\n\
             -- an identity takes integers alone: id is one no more, and each insert says it\n\
             -- ALTER TABLE part ALTER COLUMN id DROP IDENTITY;\n\
             -- ALTER TABLE part ALTER COLUMN id TYPE uuid USING id::uuid;\n\n\
             -- cannot be undone: from uuid to bigint, a value may change\n"
        ]
    );
}

#[tokio::test]
async fn another_key_is_the_developers_to_write() {
    #[entity(table = "part")]
    struct Part {
        id: Uuid,
        org_id: Uuid,
    }
    let files = Change {
        said: &[
            "Part.id: no unique index on (id); to write: its key is (id), and the one that \
             stands is (org_id, id)",
        ],
        written: &[("-- ALTER", "ALTER")],
        ..Change::of::<Part>(
            "CREATE TABLE part (id uuid, org_id uuid, PRIMARY KEY (org_id, id));",
            "INSERT INTO part VALUES (gen_random_uuid(), gen_random_uuid());",
        )
    }
    .drafted()
    .await;
    assert_eq!(
        files,
        [
            "-- to write: its key is (id), and the one that stands is (org_id, id)\n\
          -- ALTER TABLE part DROP CONSTRAINT part_pkey, ADD PRIMARY KEY (id);\n\n\
          -- down\n-- to write: what undoes it\n\
          -- ALTER TABLE part DROP CONSTRAINT part_pkey, ADD PRIMARY KEY (org_id, id);\n"
        ]
    );
}

#[tokio::test]
async fn what_postgres_refuses_is_said_and_never_written_as_if_it_ran() {
    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        views: i64,
    }
    let mut bench = Bench::new(
        "CREATE TABLE sheet (id uuid PRIMARY KEY, views integer NOT NULL);
         CREATE VIEW seen AS SELECT views FROM sheet;",
    )
    .await;
    let (files, said) = bench.drawn(&[Sheet::info()]).await;
    assert_eq!(
        said,
        [
            "Sheet.views: the column is integer, and the field reads bigint; to write: Postgres \
          refuses it as drafted"
        ]
    );
    let [file] = &files[..] else {
        panic!("{files:#?}");
    };
    assert_eq!(
        file.sql,
        "-- to write: Postgres refuses this as it stands: cannot alter type of a column used by \
         a view or rule: rule _RETURN on view seen depends on column \"views\"\n\
         -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         -- a release still running that reads sheet.views as integer fails from the moment this \
         is applied\n\
         -- ALTER TABLE sheet ALTER COLUMN views TYPE bigint;\n\n\
         -- down\n\
         -- to write: what undoes it\n\
         -- rewrites every row of sheet, which no one reads nor writes meanwhile\n\
         -- fails if a value does not fit; nothing is changed\n\
         -- ALTER TABLE sheet ALTER COLUMN views TYPE integer;\n"
    );
}

#[tokio::test]
async fn an_entity_of_a_view_is_left_and_two_that_disagree_draft_nothing() {
    #[entity(table = "digest")]
    struct Digest {
        id: Uuid,
    }
    let mut bench = Bench::new(
        "CREATE TABLE sheet (id uuid PRIMARY KEY, views integer NOT NULL);
         CREATE VIEW digest AS SELECT id FROM sheet;",
    )
    .await;
    let (files, said) = bench.drawn(&[Digest::info()]).await;
    assert_eq!(files, []);
    assert_eq!(
        said,
        [
            r#"Digest: "digest" is a view or a foreign table, and an entity reads a table; nothing drafted"#
        ]
    );

    #[entity(table = "sheet")]
    struct Sheet {
        id: Uuid,
        views: i64,
    }
    #[entity(table = "sheet")]
    struct Page {
        id: Uuid,
        views: i32,
    }
    let ended = bench.asked(&[Page::info(), Sheet::info()], "").await;
    assert_eq!(
        ended.expect_err("two entities of one table").to_string(),
        "nothing was written\n      why        two entities of \"sheet\" say two things: \
         Sheet.views: the column is integer, and the field reads bigint"
    );

    #[entity(table = "sheet")]
    struct Filed {
        id: Uuid,
        #[column(length = 4, default = "draft")]
        state: String,
    }
    let ended = bench.asked(&[Filed::info()], "").await;
    assert_eq!(
        ended.expect_err("a default no row holds").to_string(),
        "nothing was written\n      why        no migration changes what an entity says: correct \
         the entity\n      error      the default of Filed: `Filed.state` is varchar(4), and what \
         it is given does not fit"
    );

    // The column is one, and as long as the other says.
    #[entity(table = "sheet")]
    struct Stated {
        id: Uuid,
        #[column(length = 4)]
        state: String,
    }
    #[entity(table = "sheet")]
    struct Drafted {
        id: Uuid,
        #[column(default = "draft")]
        state: String,
    }
    let ended = bench.asked(&[Drafted::info(), Stated::info()], "").await;
    assert_eq!(
        ended.expect_err("a default no row holds").to_string(),
        "nothing was written\n      why        no migration changes what an entity says: correct \
         the entity\n      error      the default of Drafted: `Stated.state` is varchar(4), and \
         what it is given does not fit"
    );

    #[entity(table = "sheet")]
    struct Named {
        id: Uuid,
        #[column(length = 9)]
        name: String,
    }
    #[entity(table = "sheet")]
    struct Titled {
        id: Uuid,
        #[column(length = 20)]
        name: String,
    }
    let bench = Bench::new("CREATE TABLE sheet (id uuid PRIMARY KEY, name text NOT NULL);").await;
    let ended = bench.asked(&[Named::info(), Titled::info()], "").await;
    assert_eq!(
        ended.expect_err("two lengths of one column").to_string(),
        "nothing was written\n      why        two entities of \"sheet\" say two things: \
         Titled.name: the column is varchar(9), and the field says varchar(20)"
    );
}

/// What a round drew, read where it fails.
#[expect(clippy::print_stderr, reason = "the output of a test that fails")]
fn tell(text: &str) {
    eprintln!("{text}");
}

/// What the environment says under `name`, `otherwise` where it says nothing.
#[expect(
    clippy::disallowed_methods,
    reason = "how long a test runs is no setting of an app"
)]
fn said_by(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |said| said.parse().expect(name))
}

/// `NEST_RS_ORM_DRAFT_ROUNDS` and `NEST_RS_ORM_DRAFT_SEED` run it longer, and otherwise.
#[tokio::test]
async fn two_schemas_drawn_at_random_are_drafted_and_undone_as_a_new_database_is_made() {
    let seed = said_by("NEST_RS_ORM_DRAFT_SEED", 1);
    for seed in seed..seed + said_by("NEST_RS_ORM_DRAFT_ROUNDS", 6) {
        round(seed).await;
    }
}

/// The files of `outcome`, written after the others of `bench` with what they leave to write done
/// as rows that are none allow; and whether each can be undone.
fn written(bench: &mut Bench, files: &[DraftFile]) -> bool {
    let whole = |line: &str| {
        let line = line
            .replace("-- UPDATE", "UPDATE")
            .replace("= … ", "= NULL ");
        // Another key, where nothing points at the one that stands, or a type not every value fits.
        let written = [", ADD PRIMARY KEY (", " TYPE "];
        let line = match written.iter().any(|written| line.contains(written)) {
            true => line.replace("-- ALTER", "ALTER"),
            false => line,
        };
        (!line.starts_with("-- to write: ")).then_some(line)
    };
    for file in files {
        tell(&format!("=== {}\n{}", file.name, file.sql));
        let lines: Vec<_> = file.sql.lines().filter_map(whole).collect();
        bench.write(&(lines.join("\n") + "\n"));
    }
    let undone = |file: &DraftFile| {
        !["-- cannot be undone: ", "what undoes it"]
            .iter()
            .any(|never| file.sql.contains(never))
    };
    files.iter().all(undone)
}

/// Whether `question` says that `way` keeps each column of a table and the type of one: what
/// another rename changes besides may be left to write, and a size no field says stays. A member of
/// a group keeps the default of a column that takes its name, which no field says.
fn is_whole(question: &Question, way: &[Answer]) -> bool {
    let of_a_group =
        |answer: &Answer| matches!(answer, Answer::Rename(_, new) if new.starts_with('g'));
    let resized = |answer: &Answer| match answer {
        Answer::Rename(old, new) => old.contains('.') && is_sized(old) != is_sized(new),
        _ => false,
    };
    if way
        .iter()
        .any(|answer| of_a_group(answer) || resized(answer))
    {
        return false;
    }
    let way: Vec<_> = way.iter().map(ToString::to_string).collect();
    let asked = question.to_string();
    let mut lines = asked.lines().map(str::trim_start);
    let does = lines.find_map(|line| line.strip_prefix(&*format!("{} ", way.join(" "))));
    let does = does.unwrap_or_else(|| panic!("{way:?} is no way of {asked}"));
    let counted = does.rsplit(": ").next().unwrap_or_default();
    let counted = counted.split_once(" of its ");
    counted.is_none_or(|(there, of)| of.split(' ').next() == Some(there))
        && !does.contains(", made ")
}

/// The files of a draft each question of which is answered as `draws` says, but to keep: what no
/// entity says any more leaves.
async fn settled(
    bench: &Bench,
    entities: &[&'static EntityInfo],
    draws: &mut Draws,
) -> Vec<DraftFile> {
    let mut answers: Vec<Answer> = Vec::new();
    loop {
        let flags: Vec<_> = answers.iter().map(ToString::to_string).collect();
        let flags = flags.join(" ");
        assert!(answers.len() < 60, "{flags}");
        let outcome = match bench.answered(entities, &answers).await {
            Ok(outcome) => outcome,
            Err(ended) => {
                let ended = ended.to_string();
                let first = ended.split_once("Drop that first: --drop ");
                let (_, first) = first.unwrap_or_else(|| panic!("{flags}: {ended}"));
                answers.push(Answer::Drop(first.into()));
                continue;
            }
        };
        match outcome {
            Outcome::Asked { questions, .. } => {
                let ways = questions[0].ways();
                let ways: Vec<_> = ways
                    .filter(|way| !matches!(way, [Answer::Keep(_)]))
                    .filter(|way| is_whole(&questions[0], way))
                    .collect();
                answers.extend_from_slice(ways[draws.under(ways.len())]);
            }
            Outcome::Drafted {
                files,
                kept,
                said,
                unchecked,
                ..
            } => {
                let ordered = unchecked.iter().filter_map(|line| {
                    let (_, flag) = line.split_once(": --reorder ")?;
                    let (of, _) = flag.split_once(" makes ")?;
                    Some(Answer::Reorder(of.trim_matches('\'').to_owned()))
                });
                let left = kept.into_iter().map(|kept| Answer::Drop(kept.name));
                let left: Vec<_> = left.chain(ordered).collect();
                if left.is_empty() {
                    tell(&format!("answers: {flags}\n{}", said.join("\n")));
                    return files;
                }
                answers.extend(left);
            }
        }
    }
}

async fn round(seed: u64) {
    let mut draws = Draws(seed);
    let mut drawn = Drawn::at_first(&mut draws);
    tell(&format!("==== seed {seed}\n{drawn:?}"));
    let mut bench = Bench::new("").await;
    let empty = bench.lab.dump().await;
    let first = settled(&bench, &drawn.infos(), &mut draws).await;
    assert!(written(&mut bench, &first), "a new table is dropped");
    bench.up();
    let before = bench.lab.dump().await;
    bench.down(first.len());
    let left = gap(&bench.lab.dump().await, &empty);
    assert_eq!(left, "", "seed {seed}, undone to nothing");
    bench.up();

    let count = 1 + draws.under(8);
    let edits = drawn.edited(&mut draws, count);
    tell(&format!("==== seed {seed}, then {edits:#?}\n{drawn:?}"));
    let entities = drawn.infos();
    let files = settled(&bench, &entities, &mut draws).await;
    let undone = written(&mut bench, &files);
    bench.up();
    let after = bench.lab.dump().await;
    let again = settled(&bench, &entities, &mut draws).await;
    assert_eq!(again, [], "drafted again");

    let mut new = Bench::new("").await;
    let whole = settled(&new, &entities, &mut draws).await;
    written(&mut new, &whole);
    new.up();
    let made = new.lab.dump().await;
    assert_eq!(apart(&after, &made), "", "seed {seed}: {edits:#?}");

    if undone && !files.is_empty() {
        bench.down(files.len());
        let gap_before = gap(&bench.lab.dump().await, &before);
        assert_eq!(gap_before, "", "seed {seed}, undone: {edits:#?}");
        bench.up();
        let gap_after = gap(&bench.lab.dump().await, &after);
        assert_eq!(gap_after, "", "seed {seed}, applied again: {edits:#?}");
    }
}
