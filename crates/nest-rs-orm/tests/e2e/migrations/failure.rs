//! Covers `src/migrations/failure.rs`: a failure names its file and its line, and never a
//! value of a row nor a text the file quotes.

use futures_util::TryStreamExt as _;
use nest_rs_codegen::__private::read_sql;

use crate::child::Folder;
use crate::lab::{Lab, last_event};

/// A row's value, planted in the table, and a password in a file: no line printed may hold
/// it.
const SECRET: &str = "hunter2";

const USER: &str = "\
CREATE TABLE \"user\" (id int PRIMARY KEY, name text, age int);
INSERT INTO \"user\" VALUES (1, 'hunter2', 7), (2, 'hunter2', 8);

-- down
";

struct Case {
    name: &'static str,
    file: &'static str,
    /// The line the end names.
    at: usize,
    /// What it says.
    says: &'static str,
}

const CASES: &[Case] = &[
    Case {
        name: "the third statement, by a null",
        file: "CREATE TABLE tag (id uuid PRIMARY KEY);\nALTER TABLE \"user\" ADD COLUMN org_id uuid;\n-- the rows already there have none\nALTER TABLE \"user\"\n    ALTER COLUMN org_id SET NOT NULL; -- now\nCREATE TABLE after (id uuid);\n\n-- down\nDROP TABLE tag;\n",
        at: 4,
        says: "23502",
    },
    Case {
        name: "a word misspelt, on the last line of a long statement",
        file: "CREATE TABLE tag (id uuid PRIMARY KEY);\nCREATE TABLE post (\n    id uuid PRIMARY KEY,\n    title text NOT NUL\n);\n\n-- down\nDROP TABLE tag;\n",
        at: 4,
        says: "syntax error at or near \"NUL\"",
    },
    Case {
        name: "a parenthesis never closed, met at the end of the file's part",
        file: "CREATE TABLE tag (n int);\nCREATE TABLE post (\n    id int,\n    title text\n\n-- down\nDROP TABLE tag;\n",
        at: 4,
        says: "syntax error at end of input",
    },
    Case {
        name: "a statement cut short before a semicolon on the next line",
        file: "ALTER TABLE \"user\" ADD COLUMN title\n;\nCREATE TABLE tag (n int);\n\n-- down\n",
        at: 2,
        says: "syntax error at or near \";\"",
    },
    Case {
        name: "a statement cut short before a comment and its semicolon",
        file: "CREATE TABLE tag (n int);\nALTER TABLE \"user\" ADD COLUMN title /* its */ ;\nCREATE TABLE after (n int);\n\n-- down\n",
        at: 2,
        says: "syntax error at or near \";\"",
    },
    Case {
        name: "a column that is not there",
        file: "CREATE TABLE tag (id uuid PRIMARY KEY);\nUPDATE \"user\"\nSET emial = 'x';\n\n-- down\nDROP TABLE tag;\n",
        at: 3,
        says: "emial",
    },
    Case {
        name: "after a function whose body holds semicolons, in both forms",
        file: "CREATE FUNCTION one() RETURNS int LANGUAGE plpgsql AS $$\nBEGIN\n    PERFORM 1; PERFORM 2;\n    RETURN 1;\nEND $$;\nCREATE FUNCTION two() RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n    SELECT 1;\n    SELECT CASE WHEN true THEN 2 END;\nEND;\nCREATE UNIQUE INDEX user_name ON \"user\" (name);\n\n-- down\nDROP FUNCTION one, two;\n",
        at: 11,
        says: "23505",
    },
    Case {
        name: "the fourth line of a DO block",
        file: "CREATE TABLE tag (id uuid PRIMARY KEY);\nDO $$\nBEGIN\n    PERFORM 1;\n    UPDATE \"user\" SET age = name::int;\nEND $$;\n\n-- down\nDROP TABLE tag;\n",
        at: 5,
        says: "22P02",
    },
    Case {
        name: "a syntax error inside a function's body",
        file: "CREATE TABLE tag (id uuid PRIMARY KEY);\nCREATE FUNCTION one() RETURNS int LANGUAGE plpgsql AS $$\nBEGIN\n    RETRUN 1;\nEND $$;\n\n-- down\nDROP TABLE tag;\n",
        at: 4,
        says: "RETRUN",
    },
    Case {
        name: "a cast of the rows",
        file: "ALTER TABLE \"user\" ALTER COLUMN name TYPE int USING name::int;\n\n-- down\n",
        at: 1,
        says: "22P02",
    },
    Case {
        name: "a cast of the rows to a table's name (its sentence would quote the row)",
        file: "UPDATE \"user\" SET age = name::regclass::oid::int;\n\n-- down\n",
        at: 1,
        says: "42P01",
    },
    Case {
        name: "a check the rows break",
        file: "ALTER TABLE \"user\" ADD CONSTRAINT short CHECK (length(name) < 3);\n\n-- down\n",
        at: 1,
        says: "short",
    },
    Case {
        name: "a key that points at nothing",
        file: "ALTER TABLE \"user\" ADD CONSTRAINT boss FOREIGN KEY (age) REFERENCES \"user\" (id);\n\n-- down\n",
        at: 1,
        says: "boss",
    },
    Case {
        name: "a RAISE that quotes a row",
        file: "DO $$ DECLARE who text; BEGIN\n    SELECT name INTO who FROM \"user\" LIMIT 1;\n    RAISE WARNING 'no: %', who; RAISE EXCEPTION 'no: %', who USING ERRCODE = '42P07';\nEND $$;\n\n-- down\n",
        at: 3,
        says: "42P07",
    },
    Case {
        name: "a statement built from a row",
        file: "DO $$ DECLARE who text; BEGIN\n    SELECT name INTO who FROM \"user\" LIMIT 1;\n    EXECUTE 'DROP TABLE ' || who;\nEND $$;\n\n-- down\n",
        at: 3,
        says: "42P01",
    },
    Case {
        name: "a view that holds the column",
        file: "CREATE VIEW names AS SELECT name FROM \"user\";\nALTER TABLE \"user\" ALTER COLUMN name TYPE varchar(20);\n\n-- down\n",
        at: 2,
        says: "used by a view",
    },
    Case {
        name: "a table that others need",
        file: "CREATE TABLE pet (owner int REFERENCES \"user\");\nDROP TABLE \"user\";\n\n-- down\n",
        at: 2,
        says: "other objects depend on it",
    },
    Case {
        name: "a table already there",
        file: "CREATE TABLE \"user\" (id int);\n\n-- down\n",
        at: 1,
        says: "already exists",
    },
    Case {
        name: "a function that gives another type",
        file: "CREATE FUNCTION total() RETURNS int LANGUAGE sql AS 'SELECT 1';\nCREATE OR REPLACE FUNCTION total() RETURNS bigint LANGUAGE sql AS 'SELECT 1::bigint';\n\n-- down\n",
        at: 2,
        says: "42P13 invalid_function_definition",
    },
    Case {
        name: "a value for a column that gives its own",
        file: "CREATE TABLE tag (id int GENERATED ALWAYS AS IDENTITY);\nINSERT INTO tag (id) VALUES (1);\n\n-- down\n",
        at: 2,
        says: "428C9 generated_always",
    },
    Case {
        name: "a conflict on what no index holds",
        file: "INSERT INTO \"user\" (id, name) VALUES (9, 'x') ON CONFLICT (name) DO NOTHING;\n\n-- down\n",
        at: 1,
        says: "42P10 invalid_column_reference",
    },
    Case {
        name: "a transaction that only reads, as a standby's",
        file: "SET TRANSACTION READ ONLY;\nCREATE TABLE tag (n int);\n\n-- down\n",
        at: 2,
        says: "25006 read_only_sql_transaction",
    },
    Case {
        name: "a role's password",
        file: "ALTER ROLE nobody -- isn't there\n    LOGIN PASSWORD 'hunter2' VALID UNTIL 'infinity';\n\n-- down\n",
        at: 1,
        says: "42704 undefined_object",
    },
    Case {
        name: "a password in a block",
        file: "DO $$ BEGIN\n    EXECUTE 'ALTER ROLE nobody PASSWORD ''hunter2''';\nEND $$;\n\n-- down\n",
        at: 2,
        says: "42704 undefined_object",
    },
    Case {
        name: "a refused transaction the reader of files did not know",
        file: "CREATE TABLE tag (id int);\nCREATE TABLESPACE fast LOCATION '/tmp';\n\n-- down\n",
        at: 2,
        says: "cannot run inside a transaction block",
    },
    Case {
        name: "an isolation level set too late, with no remedy that would not help",
        file: "CREATE TABLE tag (n int);\nSET TRANSACTION ISOLATION LEVEL SERIALIZABLE;\n\n-- down\n",
        at: 2,
        says: "must be called before any query\n      outcome ",
    },
    Case {
        name: "accents before the mistake",
        file: "INSERT INTO \"user\" VALUES (9, 'éàü 日本', 1);\nSELECT 'ééé', nom FROM \"user\";\n\n-- down\n",
        at: 2,
        says: "nom",
    },
    Case {
        name: "a unique index the rows break, outside a transaction",
        file: "-- outside a transaction\nCREATE UNIQUE INDEX CONCURRENTLY user_name ON \"user\" (name);\n\n-- down\nDROP INDEX CONCURRENTLY user_name;\n",
        at: 2,
        says: "23505",
    },
];

#[tokio::test]
async fn a_failure_names_its_line_and_no_value_of_a_row() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_user", USER)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    let before = lab.schema().await;
    for case in CASES {
        folder.write("2_change", case.file);
        let text = migrate.run("up", 1);
        assert!(text.contains(case.says), "{}: {text}", case.name);
        if !case.file.starts_with("-- outside") {
            assert_eq!(lab.applied().await, ["1_user"], "{}", case.name);
            assert_eq!(lab.schema().await, before, "{}", case.name);
        }
        let json = migrate.clone().json().run("up", 1);
        assert_eq!(
            last_event(&json)["at"],
            format!("sql/2_change.sql:{}", case.at),
            "{}: {json}",
            case.name
        );
        for printed in [text, json] {
            assert!(!printed.contains(SECRET), "{}: {printed}", case.name);
        }
    }
}

/// What Postgres refuses in a sentence that quotes the file, a password within, and the code.
/// Each undoes a migration: a text left open there swallows no marker.
const QUOTED: &[(&str, &str)] = &[
    (
        "INSERT INTO \"user\" (name) VALUES ('mail' 'hunter2');",
        "42601",
    ),
    ("SELECT 1 E'\\'hunter2';", "42601"),
    ("SELECT 1 u&'hunter2';", "42601"),
    ("SELECT 1 $$hunter2$$;", "42601"),
    (
        "INSERT INTO \"user\" (id, name) VALUES ('hunter2', 1);",
        "22P02",
    ),
    (
        "INSERT INTO \"user\" (id, name) VALUES (E'hunter2', 1);",
        "22P02",
    ),
    ("ALTER ROLE nobody PASSWORD hunter2;", "42601"),
    ("ALTER ROLE nobody password\n    hunter2;", "42601"),
    ("ALTER ROLE app PASSWORD 'hunter2;", "42601"),
    ("ALTER ROLE app PASSWORD $$hunter2;", "42601"),
    ("ALTER ROLE \"app PASSWORD 'hunter2';", "42601"),
    ("DROP TABLE \"user\"; /* PASSWORD 'hunter2'", "42601"),
    (
        "CREATE FUNCTION f() RETURNS text LANGUAGE plpgsql AS $$\nBEGIN\n    RETURN 'a' 'hunter2';\nEND $$;",
        "42601",
    ),
    (
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS 'SELECT ''hunter2''::int';",
        "22P02",
    ),
];

#[tokio::test]
async fn a_failure_says_no_password_the_file_holds() {
    let lab = Lab::new().await;
    let folder = Folder::new(&[("1_user", USER), ("2_change", "SELECT 1;\n\n-- down\n")]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    for (undo, code) in QUOTED {
        folder.write("2_change", &format!("SELECT 1;\n\n-- down\n{undo}\n"));
        for migrate in [migrate.clone(), migrate.clone().json()] {
            let printed = migrate.run("down", 1);
            assert!(printed.contains(code), "{undo}: {printed}");
            assert!(printed.contains("sql/2_change.sql:"), "{undo}: {printed}");
            assert!(!printed.contains(SECRET), "{undo}: {printed}");
        }
    }
}

#[tokio::test]
async fn a_commit_refused_names_the_file_alone() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[(
        "1_a",
        "CREATE TABLE a (n int PRIMARY KEY);\n\
         CREATE TABLE b (n int REFERENCES a DEFERRABLE INITIALLY DEFERRED);\n\
         INSERT INTO b VALUES (7);\n\n-- down\n",
    )]);
    let printed = folder.on(lab.url()).json().run("up", 1);
    let end = last_event(&printed);
    assert_eq!(end["at"], "sql/1_a.sql");
    assert_eq!(end["code"], "23503 foreign_key_violation");
    assert_eq!(
        (&end["table"], &end["outcome"]),
        (&"b".into(), &"rolled back".into())
    );
    assert!(lab.is("to_regclass('a') IS NULL").await);
}

/// A difference would name the wrong line.
#[tokio::test]
async fn a_files_statements_are_counted_as_the_server_counts_them() {
    let mut lab = Lab::new().await;
    lab.execute("CREATE TABLE a (n int); CREATE TABLE b (n int); CREATE TABLE t (n int)")
        .await;
    let texts = [
        "SELECT 1;; SELECT 2;",
        "SELECT ';', 1 AS \"a;b\", 'it''s;'; SELECT 2",
        r"SELECT E'\';', '\'; SELECT 2",
        "SELECT E'a'\n'\\';' -- it's\n\n '\\';'; SELECT 2",
        "SELECT E'a',\n'\\'; SELECT 2",
        "SELECT E'a'\r'\\';' -- it's\r '\\';'; SELECT 2",
        "SELECT 1; -- ;\rSELECT 2; SELECT 3",
        "SELECT 1;\x0b; SELECT 2;\x0b",
        r"SELECT U&'d\0061t;a', B'101', X'1F', N';'; SELECT 2",
        "SELECT $$ ; $a$ ; $$, $a$ ; $$ ; $a$; SELECT 2",
        "SELECT $été$ ; $été$; SELECT 2",
        "/* ; /* ; */ ; */ SELECT 1; -- ;\n SELECT 2",
        "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2)); SELECT 1",
        "DO $$ BEGIN IF 1 = 1 THEN PERFORM 1; END IF; END $$; SELECT 1",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT CASE WHEN true THEN 1 END; END; SELECT 1",
        "CREATE OR REPLACE PROCEDURE p() BEGIN ATOMIC INSERT INTO a VALUES (1); END; CALL p()",
        "CREATE FUNCTION g(n int) RETURNS int LANGUAGE sql RETURN CASE WHEN n > 1 THEN 1 ELSE 2 END; SELECT g(1)",
        "CREATE SCHEMA s CREATE TABLE u (n int) CREATE VIEW v AS SELECT n FROM u; SELECT 1",
        "SELECT 'a'\n'b;c'; SELECT 5 -- no semicolon at the end",
        "SELECT 1 AS \"é;\"; SELECT 2 AS e; SELECT 1 AS case_, 3 AS \"end\"",
        "CREATE TABLE \"begin\" (\"end\" int); SELECT 1",
        "SELECT (ARRAY[1,2])[1]; SELECT '{\"a\": 1}'::jsonb -> 'a'; SELECT 1 / 2; SELECT 3 - -1",
    ];
    let mut session = lab.session().await;
    for text in texts {
        let answers = sqlx::raw_sql(text).fetch_many(&mut session);
        let answers: Vec<_> = answers.try_collect().await.expect(text);
        let served = answers.iter().filter(|answer| answer.is_left()).count();
        assert_eq!(read_sql(text).0.len(), served, "{text}");
    }
}
