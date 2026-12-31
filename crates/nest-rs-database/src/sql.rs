//! [`Sql`] — a statement being written.

use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::mem;
use std::ops::Range;

use crate::column_name::ColumnName;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::expression::Expr;
use crate::reference::Reference;
use crate::relation::Related;
use crate::row_filter::{LIVE_ALONE, Reaches};
use crate::statement::{Binding, Kind, Mark, ReadApart, ReadFor, Reading, RelatedAt, Statement};
use crate::table::Join;
use crate::value::{Named, SqlType, Value};

/// What a statement calls the row it reads or writes: never its table's own name, which
/// another column may bear.
pub(crate) const ROW: &str = "t1";

/// An operator between its two operands, the server's own. One with no schema is looked for on the
/// app's search path, where another role may have left one nearer to a `varchar`, to an enum, to an
/// array or to a domain (CVE-2018-1058): so are a function and a type, which say `pg_catalog.`
/// everywhere.
macro_rules! operator {
    ($operator:literal) => {
        concat!(" OPERATOR(pg_catalog.", $operator, ") ")
    };
}
pub(crate) use operator;

/// `name` as a statement writes it, after its schema where it has one.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('.', "\".\""))
}

/// The row a column is read off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Row {
    /// The one of the `n`th table the statement names, its own being the first.
    Of(usize),
    /// The one a write found, as it stood.
    Old,
}

/// What a statement calls it.
impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Of(table) => write!(f, "t{table}"),
            Self::Old => f.write_str("old"),
        }
    }
}

/// What closes the `COALESCE(` around a value read under a cast. A native enum is so matched with
/// its type as the statement is parsed, which its cast alone would hide: Postgres drops the null.
struct Uncovered(SqlType);

impl fmt::Display for Uncovered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ", NULL::{}){}", Named(self.0), self.0.cast())
    }
}

/// What a statement reads a column of a row by.
pub(crate) struct Selected<'c>(pub(crate) Row, pub(crate) &'c ColumnInfo);

impl fmt::Display for Selected<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(row, ColumnInfo { name, sql, .. }) = self;
        match sql.cast() {
            "" => write!(f, "{row}.\"{name}\""),
            _ => write!(f, "COALESCE({row}.\"{name}\"{}", Uncovered(*sql)),
        }
    }
}

/// Whose word a condition is, and what more rows met through a relation of it would do.
#[derive(Clone, Copy, PartialEq)]
enum Voice {
    /// What a caller asks for, or an app of everyone's rows.
    Asked,
    /// The same, and what a write of many finds its rows by.
    Finds,
    /// A rule's, where they would open more of its rows.
    Opens,
    /// A rule's, under a `!` or a denial, where they would bar more of them.
    Bars,
}

/// A text made of texts of the source and of `$n::type`, each value bound beside it: nothing
/// here takes a text a caller built.
pub(crate) struct Sql {
    kind: Kind,
    collection: &'static str,
    text: String,
    bound: Binding,
    /// The row its columns are read off here.
    row: Row,
    /// How many tables it names.
    tables: usize,
    /// What the rows of a table it reaches from here are held to.
    reaches: Reaches,
    /// Whose word is written here.
    voice: Voice,
    /// Where an insert gives what `.given()` reads, the columns that may be null it leaves unsaid.
    unsaid: Option<Vec<&'static ColumnInfo>>,
    /// The rows joined to those it reads, which what is written next may read.
    joined: Vec<Join>,
    /// Whether the rows it finds are locked, as a write's are.
    locks: bool,
    /// The row whose groups are asked for.
    grouped: Option<Row>,
}

const NOT_GIVEN: &str = "`.given()` is what the insert of an `.or_update` gives a column, and this \
                         write has none";

impl Sql {
    /// The statement on the table of `entity` that `head` starts, which `table.rs` alone writes. A row
    /// found by a write that changed while it was waited for is asked again beside the row it was
    /// joined to, and never the one it points to since: nothing is joined to it
    /// (`.claude/decisions/the-orm-walks-and-locks.md`). The rows a relation reaches from it are held to
    /// `reaches`, except inside a select it holds, or a rule, which say their own.
    pub(crate) fn starting(
        kind: Kind,
        entity: &'static EntityInfo,
        reaches: Reaches,
        head: &'static str,
    ) -> Self {
        Self {
            kind,
            collection: entity.table.name(),
            text: head.to_owned(),
            bound: Binding::of(entity),
            row: Row::Of(1),
            tables: 1,
            reaches,
            voice: Voice::Asked,
            unsaid: None,
            joined: Vec::new(),
            locks: kind == Kind::Write,
            grouped: None,
        }
    }

    /// The statement it is, once written.
    pub(crate) fn ended(self, operation: &'static str) -> Statement {
        Statement {
            kind: self.kind,
            operation,
            collection: Some(self.collection),
            text: Cow::Owned(self.text),
            bound: Some(self.bound),
        }
    }

    pub(crate) fn push(&mut self, text: &'static str) {
        self.text.push_str(text);
    }

    /// Say that each row it answers holds the columns of `entity`, written next off the row read here.
    pub(crate) fn reads(&mut self, entity: &'static EntityInfo) {
        self.reads_at(entity, 0..entity.columns.len());
    }

    fn reads_at(&mut self, entity: &'static EntityInfo, places: Range<usize>) {
        self.bound.readings.push(Reading::Columns {
            entity,
            places,
            row: self.row,
            at: self.text.len(),
        });
    }

    /// Say for whom each of these is read.
    pub(crate) fn read_for(&mut self, read: ReadFor) {
        self.bound.read_for = Some(read);
    }

    /// Say that it answers how many rows it wrote, before anything else.
    pub(crate) fn tallied(&mut self) {
        self.bound.tallied = true;
    }

    /// How many values each row it answers holds so far.
    pub(crate) fn width(&self) -> usize {
        self.bound.answers().count()
    }

    /// Write what stands before one value more.
    fn joint(&mut self) {
        if !self.bound.readings.is_empty() {
            self.push(", ");
        }
    }

    /// Write the column at `place` of the row of `entity` read here, one value more of what it
    /// answers.
    pub(crate) fn reads_column(&mut self, entity: &'static EntityInfo, place: usize) {
        self.joint();
        self.reads_at(entity, place..place + 1);
        self.selected(&entity.columns[place]);
    }

    /// Write what `by` is of the row of `entity` read here, a `sql`, one value more of what it
    /// answers.
    pub(crate) fn chosen(&mut self, entity: &'static EntityInfo, by: Expr, sql: SqlType) {
        if let Some(name) = by.plain() {
            return self.reads_column(entity, entity.place(name));
        }
        self.computed(by, sql);
    }

    /// Write what `by` is, a `sql`, one value more of what it answers.
    pub(crate) fn computed(&mut self, by: Expr, sql: SqlType) {
        self.joint();
        let from = self.text.len();
        let cast = !sql.cast().is_empty();
        if cast {
            self.push("COALESCE(");
        }
        by.write(self);
        if cast {
            self.write(format_args!("{}", Uncovered(sql)));
        }
        let at = from..self.text.len();
        self.bound.readings.push(Reading::Computed { sql, at });
    }

    /// Write `column` as a statement reads it.
    pub(crate) fn selected(&mut self, column: &ColumnInfo) {
        let row = self.row;
        self.write(format_args!("{}", Selected(row, column)));
    }

    /// Say that each row it answers holds one more, of `target`, that a relation reaches, found by its
    /// column at `by`, and what `beside` says is read beside that one.
    pub(crate) fn joined(
        &mut self,
        (target, by): (&'static EntityInfo, usize),
        beside: impl FnOnce(&mut Self),
    ) {
        let (place, from) = (self.bound.related.len(), self.width());
        self.bound.related.push(RelatedAt::Joined {
            by,
            values: 0,
            within: 0,
            read_for: None,
        });
        beside(self);
        self.bound.related[place] = RelatedAt::Joined {
            by,
            values: self.width() - from,
            within: self.bound.related.len() - place - 1,
            read_for: self.reaches.asks(target, false).map(|(read, _)| read),
        };
    }

    /// Say that a statement of its own reads what `related` reaches from the key each row it answers
    /// holds at `near`, `keyed` where it was written for this alone.
    pub(crate) fn reads_apart(&mut self, near: usize, keyed: bool, related: Related) {
        self.bound.calls |= related.can_fail();
        let place = self.bound.apart.len();
        self.bound.related.push(RelatedAt::Apart { place, keyed });
        self.bound.apart.push(ReadApart {
            near,
            related,
            reaches: self.reaches,
        });
    }

    /// Say that each row it answers holds a `sql` it computes, which is written next.
    pub(crate) fn answers(&mut self, sql: SqlType) {
        let at = self.text.len()..self.text.len();
        self.bound.readings.push(Reading::Computed { sql, at });
    }

    /// Say at which places each row it answers holds its key.
    pub(crate) fn keyed_at(&mut self, places: Vec<usize>) {
        self.bound.key = places;
    }

    /// Say that it holds SQL written out, which may call what writes.
    pub(crate) fn calls(&mut self) {
        self.bound.calls = true;
    }

    /// Say that it asks for the rows `references` point to.
    pub(crate) fn points(&mut self, references: Vec<Reference>) {
        self.bound.references = references;
    }

    /// Say that what follows is written into the column at `place`, or into none.
    pub(crate) fn writes(&mut self, place: Option<usize>) {
        self.bound.written.push(Mark {
            place,
            text: self.text.len(),
            values: self.bound.values.len(),
        });
    }

    /// Write the column `name` of the row its columns are read off here.
    pub(crate) fn column(&mut self, name: ColumnName) {
        let row = self.row;
        self.write(format_args!("{row}.\"{name}\""));
    }

    /// Say that an insert gives what `.given()` reads from here, and leaves `unsaid` the columns
    /// that may be null: `excluded` holds what fills a new row there.
    pub(crate) fn gives(&mut self, unsaid: Vec<&'static ColumnInfo>) {
        self.unsaid = Some(unsaid);
    }

    /// Write what the insert gives the column `name`, or refuse it where there is none.
    pub(crate) fn given(&mut self, name: ColumnName) {
        let Some(unsaid) = &self.unsaid else {
            return self.bind(Value::Refused(SqlType::Text, NOT_GIVEN));
        };
        match unsaid.iter().find(|column| column.name == name) {
            Some(column) => self.bind(Value::Null(column.sql)),
            None => self.write(format_args!("excluded.\"{name}\"")),
        }
    }

    /// Write the place of the `nth` value it answers, the first being 1, which stands for it.
    pub(crate) fn nth(&mut self, nth: usize) {
        self.write(format_args!("{nth}"));
    }

    /// Write `name` alone, as the column a write sets is said.
    pub(crate) fn name(&mut self, name: ColumnName) {
        self.write(format_args!("\"{name}\""));
    }

    /// Write `name` and `place` after it, as a list of rows names the column there.
    pub(crate) fn numbered(&mut self, name: &'static str, place: usize) {
        self.write(format_args!("{name}{place}"));
    }

    /// Say that what is written becomes a `sql`.
    pub(crate) fn cast(&mut self, sql: SqlType) {
        self.write(format_args!("::{}", Named(sql)));
    }

    /// What the rows of one more table are called, whose columns may be written before its name.
    pub(crate) fn another(&mut self) -> Row {
        self.tables += 1;
        Row::Of(self.tables)
    }

    /// Write `table`, a name or what stands for one, and that its rows are called `row`. `table.rs`
    /// alone asks for it.
    pub(crate) fn called(&mut self, table: &'static str, row: Row) {
        self.write(format_args!("{table} AS {row}"));
    }

    /// Write `table`, the name of one more, and what its rows are called: the row whose columns
    /// are then read.
    pub(crate) fn table(&mut self, table: &'static str) -> Row {
        let row = self.another();
        self.called(table, row);
        row
    }

    /// The row its columns are read off here.
    pub(crate) fn row(&self) -> Row {
        self.row
    }

    /// What `write` writes, its columns read off `row`.
    pub(crate) fn off(&mut self, row: Row, write: impl FnOnce(&mut Self)) {
        let around = mem::replace(&mut self.row, row);
        write(self);
        self.row = around;
    }

    /// Say that `joins` are joined to the rows it reads, each written already.
    pub(crate) fn joins(&mut self, joins: Vec<Join>) {
        self.joined.extend(joins);
    }

    /// The row that `related` reaches from the one read here, where it is joined to it.
    pub(crate) fn joining(&self, related: &Related) -> Option<Row> {
        // One that is needed meets what is asked of it: a value of it asks no more.
        let same = |by: &Related| by == related || by.needed && related.goes_as(by);
        let same = |join: &&Join| join.near == self.row && same(&join.related);
        self.joined.iter().find(same).map(|join| join.row)
    }

    /// What `write` writes, which a row can fail and so reads none of those joined: the server may
    /// compute it of one before what holds that one to its reader.
    pub(crate) fn without_joined(&mut self, write: impl FnOnce(&mut Self)) {
        let around = mem::take(&mut self.joined);
        write(self);
        self.joined = around;
    }

    /// What `write` writes, what is asked of the row read here being asked of its groups.
    pub(crate) fn groups(&mut self, write: impl FnOnce(&mut Self)) {
        let around = self.grouped.replace(self.row);
        write(self);
        self.grouped = around;
    }

    /// Whether what is written here is asked of a group, and of no row.
    pub(crate) fn is_of_a_group(&self) -> bool {
        self.grouped == Some(self.row)
    }

    /// What the rows of a table it reaches from here are held to.
    pub(crate) fn reaches(&self) -> Reaches {
        self.reaches
    }

    /// What `write` writes, the rows of a table it reaches being held to `reaches`.
    pub(crate) fn reaching(&mut self, reaches: Reaches, write: impl FnOnce(&mut Self)) {
        let around = mem::replace(&mut self.reaches, reaches);
        write(self);
        self.reaches = around;
    }

    /// What `write` writes, the word of a rule: a relation of it is the policy's, which no grant on
    /// what it reaches narrows.
    pub(crate) fn ruled(&mut self, write: impl FnOnce(&mut Self)) {
        let around = mem::replace(&mut self.voice, Voice::Opens);
        self.reaching(LIVE_ALONE, write);
        self.voice = around;
    }

    /// What `write` writes, by which a write of many finds its rows.
    pub(crate) fn finds(&mut self, write: impl FnOnce(&mut Self)) {
        let around = mem::replace(&mut self.voice, Voice::Finds);
        write(self);
        self.voice = around;
    }

    /// Whether a write of many finds its rows by what is written here.
    pub(crate) fn is_found_by(&self) -> bool {
        self.voice == Voice::Finds
    }

    /// What `write` writes, which stands under a `!`.
    pub(crate) fn negated(&mut self, write: impl FnOnce(&mut Self)) {
        let around = self.voice;
        self.voice = match around {
            Voice::Asked | Voice::Finds => around,
            Voice::Opens => Voice::Bars,
            Voice::Bars => Voice::Opens,
        };
        write(self);
        self.voice = around;
    }

    /// Whether what is written here is the word of a rule.
    pub(crate) fn is_ruled(&self) -> bool {
        matches!(self.voice, Voice::Opens | Voice::Bars)
    }

    /// Say whether it locks the rows it reads.
    pub(crate) fn locking(&mut self, locks: bool) {
        self.locks = locks;
    }

    /// Whether it does.
    pub(crate) fn locks(&self) -> bool {
        self.locks
    }

    /// The version it found of a row it locks, which it may have waited for.
    pub(crate) fn found(&self) -> Option<Row> {
        self.locks.then_some(match self.kind {
            Kind::Write => Row::Old,
            _ => self.row,
        })
    }

    /// Whether what is written here bars the rows meeting it.
    pub(crate) fn bars(&self) -> bool {
        self.voice == Voice::Bars
    }

    /// Bind `value`, and write the place it stands at, its type beside it: sqlx keeps a
    /// prepared statement by its text alone (`.claude/upstream/sqlx.md`). One no column is to
    /// be given becomes its refusal here, which no statement holding it is sent past.
    pub(crate) fn bind(&mut self, value: Value) {
        self.bind_as(value.sql(), value);
    }

    /// The same, `sql` being the type of the column it was read from: an enum is read as a text.
    pub(crate) fn bind_as(&mut self, sql: SqlType, value: Value) {
        let refused = value.unwritable().map(|why| Value::Refused(sql, why));
        self.bound.values.push(refused.unwrap_or(value));
        let place = self.bound.values.len();
        self.write(format_args!("${place}{}::{}", sql.cast(), Named(sql)));
    }

    fn write(&mut self, text: fmt::Arguments<'_>) {
        let written = self.text.write_fmt(text);
        debug_assert!(written.is_ok(), "a text takes whatever it is given");
    }
}
