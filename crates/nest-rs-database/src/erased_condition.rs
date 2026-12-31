//! [`ErasedCondition`] — a condition whose entity its keeper knows, and not its type.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::expression::Expr;
use crate::truth::Truth;
use crate::value::Value;

/// What a row meets, its entity said beside it: an ability keeps one for each of the entities
/// its rules name.
#[derive(Clone, PartialEq)]
pub struct ErasedCondition(pub(crate) Node);

impl<E> From<Condition<E>> for ErasedCondition {
    fn from(condition: Condition<E>) -> Self {
        Self(condition.node)
    }
}

impl ErasedCondition {
    /// The one every row meets.
    pub fn always() -> Self {
        Self(Node::All(Vec::new()))
    }

    /// The one no row meets.
    pub fn never() -> Self {
        Self(Node::Any(Vec::new()))
    }

    /// The one a row meets by meeting each of `conditions`.
    pub fn all(conditions: Vec<Self>) -> Self {
        Self(Node::all(conditions.into_iter().map(|held| held.0)))
    }

    /// The one a row meets by meeting any of `conditions`.
    pub fn any(conditions: Vec<Self>) -> Self {
        Self(Node::any(conditions.into_iter().map(|held| held.0)))
    }

    /// The one a row meets by not meeting this: a null compared in it is met by neither.
    pub fn negated(self) -> Self {
        Self(Node::Not(Box::new(self.0)))
    }

    /// The same, asked of the row a write found, as it stood.
    pub fn of_old(self) -> Self {
        Self(Node::OfOld(Box::new(self.0)))
    }

    /// Whether its shape alone says that every row meets it.
    pub fn is_always(&self) -> bool {
        self.0.is_always()
    }

    /// Whether its shape alone says that no row meets it.
    pub fn is_never(&self) -> bool {
        self.0.is_never()
    }

    /// Whether its shape alone says that every row decides it, as [`decide`](Self::decide) does: it
    /// sets a column beside a value Rust compares as the database, and nothing else.
    pub fn is_told(&self) -> bool {
        self.0.is_told()
    }

    /// The columns of its row it reads, but in `old`, each once.
    pub fn columns(&self) -> Vec<ColumnName> {
        let (mut read, mut each) = (Vec::new(), Vec::new());
        self.0.columns(&mut read);
        for column in read {
            if !each.contains(&column) {
                each.push(column);
            }
        }
        each
    }

    /// Whether the values `set` sets say alone that no row holding them meets it: that one of them
    /// is not what it holds its column to. What it asks otherwise is the database's to say.
    pub(crate) fn excludes(&self, set: &Changeset) -> bool {
        self.0.excludes(set)
    }

    /// Whether its shape alone says that every row meeting it holds `value` in `column`.
    pub(crate) fn holds(&self, column: ColumnName, value: &Value) -> bool {
        self.0.holds(column, value)
    }

    /// The columns a row meeting it holds one value in, `pinned` with it, and in `other` those
    /// it asks anything else of.
    pub fn pins(&self, pinned: &mut Vec<(ColumnName, Value)>, other: &mut Vec<ColumnName>) {
        self.0.pins(pinned, other);
    }

    /// What it is of the row that holds `row` of each of its columns, as the database would find it.
    pub fn decide(&self, row: &dyn Fn(ColumnName) -> Option<Value>) -> Truth {
        self.0.decide(row)
    }
}

impl Expr {
    /// What it is of the row that holds `row` of each of its columns, where that row says it alone.
    fn held(&self, row: &dyn Fn(ColumnName) -> Option<Value>) -> Option<Cow<'_, Value>> {
        let held = match self {
            Self::Value(value) => Cow::Borrowed(value),
            Self::Column(name) | Self::Virtual(name) => Cow::Owned(row(*name)?),
            Self::Caseless(_)
            | Self::Position(..)
            | Self::Written(..)
            | Self::Sure(..)
            | Self::Literal(_)
            | Self::Given(_)
            | Self::Select(_)
            | Self::Related(_)
            | Self::Met(_) => return None,
        };
        // Its statement is never sent.
        (!matches!(*held, Value::Refused(..))).then_some(held)
    }
}

impl Op {
    /// Whether it is decided of any value of the type of `value` beside it.
    fn is_told(self, value: &Value) -> bool {
        let equal = |value: &Value| value.equals(value).is_some();
        match (self, value) {
            (Self::Eq | Self::Ne, _) => equal(value),
            (Self::Lt | Self::Lte | Self::Gt | Self::Gte, _) => value.ranks(value).is_some(),
            (Self::In, Value::List(_, items)) => items.iter().all(equal),
            _ => false,
        }
    }

    /// What it is of the values at its two sides.
    fn decide(self, left: &Value, right: &Value) -> Truth {
        let equal = |right: &Value| match (left, right) {
            (Value::Null(_), _) | (_, Value::Null(_)) => Truth::Unknown,
            _ => left.equals(right).map_or(Truth::Undecidable, Truth::of),
        };
        let ranks = |is: fn(Ordering) -> bool| match (left, right) {
            (Value::Null(_), _) | (_, Value::Null(_)) => Truth::Unknown,
            _ => {
                let rank = left.ranks(right).map(is);
                rank.map_or(Truth::Undecidable, Truth::of)
            }
        };
        match (self, right) {
            (Self::Eq, _) => equal(right),
            (Self::Ne, _) => !equal(right),
            (Self::Lt, _) => ranks(Ordering::is_lt),
            (Self::Lte, _) => ranks(Ordering::is_le),
            (Self::Gt, _) => ranks(Ordering::is_gt),
            (Self::Gte, _) => ranks(Ordering::is_ge),
            (Self::In, Value::List(_, items)) => Truth::any(items.iter().map(equal)),
            (Self::In, Value::Null(_)) => Truth::Unknown,
            // The collation of a column says what a pattern finds, and the order of two texts.
            (Self::In | Self::Like | Self::ILike, _) => Truth::Undecidable,
        }
    }
}

impl Node {
    pub(crate) fn is_always(&self) -> bool {
        match self {
            Self::All(nodes) => nodes.iter().all(Self::is_always),
            Self::Any(nodes) => nodes.iter().any(Self::is_always),
            Self::Not(node) => node.is_never(),
            Self::OfOld(node) => node.is_always(),
            _ => false,
        }
    }

    fn is_never(&self) -> bool {
        match self {
            Self::All(nodes) => nodes.iter().any(Self::is_never),
            Self::Any(nodes) => nodes.iter().all(Self::is_never),
            Self::Not(node) => node.is_always(),
            Self::OfOld(node) => node.is_never(),
            _ => false,
        }
    }

    fn is_told(&self) -> bool {
        let plain = |held: &Expr| matches!(held, Expr::Column(_) | Expr::Virtual(_));
        match self {
            Self::Compare(held, op, Expr::Value(value)) => plain(held) && op.is_told(value),
            Self::Null(held, _) | Self::Holds(held) => plain(held),
            Self::All(nodes) | Self::Any(nodes) => nodes.iter().all(Self::is_told),
            Self::Not(node) => node.is_told(),
            _ => false,
        }
    }

    fn decide(&self, row: &dyn Fn(ColumnName) -> Option<Value>) -> Truth {
        let sides = |left: &Expr, right: &Expr, is: &dyn Fn(&Value, &Value) -> Truth| {
            let (left, right) = (left.held(row), right.held(row));
            left.zip(right)
                .map_or(Truth::Undecidable, |(left, right)| is(&left, &right))
        };
        match self {
            Self::Compare(left, op, right) => {
                sides(left, right, &|left, right| op.decide(left, right))
            }
            Self::Distinct(left, right) => sides(left, right, &|left, right| match (left, right) {
                (Value::Null(_), Value::Null(_)) => Truth::False,
                (Value::Null(_), _) | (_, Value::Null(_)) => Truth::True,
                _ => !Op::Eq.decide(left, right),
            }),
            Self::Null(held, null) => held.held(row).map_or(Truth::Undecidable, |held| {
                Truth::of(matches!(*held, Value::Null(_)) == *null)
            }),
            Self::Holds(held) => match held.held(row).as_deref() {
                Some(Value::Bool(held)) => Truth::of(*held),
                Some(Value::Null(_)) => Truth::Unknown,
                _ => Truth::Undecidable,
            },
            Self::All(nodes) => Truth::all(nodes.iter().map(|node| node.decide(row))),
            Self::Any(nodes) => Truth::any(nodes.iter().map(|node| node.decide(row))),
            Self::Not(node) => !node.decide(row),
            Self::Sure(..)
            | Self::Among(..)
            | Self::Related(_)
            | Self::ReachedFrom(_)
            | Self::OfOld(_)
            | Self::After { .. } => Truth::Undecidable,
        }
    }

    fn excludes(&self, set: &Changeset) -> bool {
        let another = |column: &ColumnName, held: &[Value]| {
            let set = set.kept_as_given(*column);
            set.is_some_and(|set| !held.contains(set))
        };
        match self {
            Self::Compare(Expr::Column(column), Op::Eq, Expr::Value(held)) => {
                another(column, std::slice::from_ref(held))
            }
            Self::Compare(Expr::Column(column), Op::In, Expr::Value(Value::List(_, held))) => {
                another(column, held)
            }
            Self::All(nodes) => nodes.iter().any(|node| node.excludes(set)),
            Self::Any(nodes) => nodes.iter().all(|node| node.excludes(set)),
            _ => false,
        }
    }

    fn holds(&self, column: ColumnName, value: &Value) -> bool {
        match self {
            Self::Compare(Expr::Column(held), Op::Eq, Expr::Value(to)) => {
                *held == column && to == value
            }
            Self::All(nodes) => nodes.iter().any(|node| node.holds(column, value)),
            Self::Any(nodes) => {
                !nodes.is_empty() && nodes.iter().all(|node| node.holds(column, value))
            }
            _ => false,
        }
    }

    pub(crate) fn columns(&self, columns: &mut Vec<ColumnName>) {
        match self {
            Self::Compare(left, _, right) | Self::Distinct(left, right) => {
                left.columns(columns);
                right.columns(columns);
            }
            Self::Null(held, _) | Self::Holds(held) => held.columns(columns),
            Self::Sure(_, slots) => slots.iter().for_each(|slot| slot.columns(columns)),
            Self::All(nodes) | Self::Any(nodes) => {
                nodes.iter().for_each(|node| node.columns(columns));
            }
            Self::Not(node) => node.columns(columns),
            Self::Among(held, ..) => held.columns(columns),
            Self::Related(related) => columns.push(related.near),
            Self::ReachedFrom(origin) => columns.push(origin.related.far),
            Self::After { key, .. } => columns.extend(key.iter().map(|(column, _)| column.name)),
            // Not the row they are asked of.
            Self::OfOld(_) => {}
        }
    }

    /// Whether all it asks is what [`pins`](Self::pins) says it holds.
    pub(crate) fn pins_alone(&self) -> bool {
        match self {
            Self::Compare(Expr::Column(_), Op::Eq, Expr::Value(_)) => true,
            Self::All(nodes) => nodes
                .iter()
                .all(|node| node.is_said_by(nodes) || node.pins_alone()),
            _ => false,
        }
    }

    /// Whether it is what a group's equality, one of `nodes`, adds: a value is no null.
    fn is_said_by(&self, nodes: &[Self]) -> bool {
        let Self::Null(Expr::Column(held), false) = self else {
            return false;
        };
        nodes.iter().any(|node| {
            matches!(node, Self::Compare(Expr::Column(column), Op::Eq, Expr::Value(_)) if column == held)
        })
    }

    pub(crate) fn pins(&self, pinned: &mut Vec<(ColumnName, Value)>, other: &mut Vec<ColumnName>) {
        match self {
            Self::Compare(Expr::Column(column), Op::Eq, Expr::Value(value)) => {
                pinned.push((*column, value.clone()));
            }
            Self::All(nodes) => {
                for node in nodes.iter().filter(|node| !node.is_said_by(nodes)) {
                    node.pins(pinned, other);
                }
            }
            // The row its key points to is asked of, and not the key.
            Self::Related(_) => {}
            constrained => constrained.columns(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::SqlType;

    #[test]
    fn a_condition_holds_a_column_to_a_value_where_every_row_meeting_it_has_it() {
        let [key, other] = ["author_id", "org_id"].map(ColumnName::new);
        let asked = |column, op, value| {
            Node::Compare(Expr::Column(column), op, Expr::Value(Value::BigInt(value)))
        };
        let one = || asked(key, Op::Eq, 1);
        let two = || asked(key, Op::Eq, 2);
        let org = || asked(other, Op::Eq, 1);
        for (node, held) in [
            (one(), true),
            (two(), false),
            (org(), false),
            (asked(key, Op::Ne, 1), false),
            (Node::All(vec![org(), one()]), true),
            (Node::All(vec![org(), two()]), false),
            (Node::All(vec![]), false),
            (Node::Any(vec![one(), Node::All(vec![org(), one()])]), true),
            (Node::Any(vec![one(), org()]), false),
            (Node::Any(vec![]), false),
            (Node::Not(Box::new(one())), false),
            // Asked of the row an update found, and not of the one it leaves.
            (Node::OfOld(Box::new(one())), false),
        ] {
            let holds = ErasedCondition(node).holds(key, &Value::BigInt(1));
            assert_eq!(holds, held);
        }
    }

    /// What `node` is of a row whose columns are `row`'s, each named by its place.
    fn decided(node: Node, row: &[Value]) -> Truth {
        let held = |name: ColumnName| row.get(name.field().parse::<usize>().ok()?).cloned();
        ErasedCondition(node).decide(&held)
    }

    const LEFT: Expr = Expr::Column(ColumnName::new("0"));
    const RIGHT: Expr = Expr::Virtual(ColumnName::new("1"));

    fn asked(op: Op) -> Node {
        Node::Compare(LEFT, op, RIGHT)
    }

    fn list(items: impl IntoIterator<Item = i64>) -> Value {
        Value::List(
            &SqlType::BigInt,
            items.into_iter().map(Value::BigInt).collect(),
        )
    }

    #[test]
    fn a_null_compared_is_unknown_but_beside_an_empty_list() {
        let null = || Value::Null(SqlType::BigInt);
        let (one, none) = (|| Value::BigInt(1), || list([]));
        for (op, row, is) in [
            (Op::Eq, [null(), one()], Truth::Unknown),
            (Op::Ne, [one(), null()], Truth::Unknown),
            (Op::Lt, [null(), null()], Truth::Unknown),
            (Op::In, [null(), list([1])], Truth::Unknown),
            (Op::In, [null(), none()], Truth::False),
            (Op::In, [one(), none()], Truth::False),
            (Op::In, [one(), null()], Truth::Unknown),
        ] {
            assert_eq!(decided(asked(op), &row), is, "{row:?}");
            let not = decided(Node::Not(Box::new(asked(op))), &row);
            assert_eq!(not, !is, "{row:?}");
        }
        for (row, is) in [
            ([null(), null()], Truth::False),
            ([null(), one()], Truth::True),
            ([one(), one()], Truth::False),
        ] {
            assert_eq!(decided(Node::Distinct(LEFT, RIGHT), &row), is, "{row:?}");
        }
        assert_eq!(decided(Node::Holds(LEFT), &[null()]), Truth::Unknown);
        assert_eq!(decided(Node::Null(LEFT, true), &[null()]), Truth::True);
        assert_eq!(decided(Node::Null(LEFT, false), &[null()]), Truth::False);
    }

    #[test]
    fn two_values_are_equal_where_the_database_finds_them_so() {
        let decimal = |text: &str| Value::Numeric(text.parse().expect("a decimal"));
        let text = |text: &str| Value::Text(text.into());
        const STATUS: SqlType = SqlType::Enum("status", &["draft", "live"]);
        for (row, is) in [
            ([decimal("1.0"), decimal("1.00")], Truth::True),
            ([Value::Double(-0.0), Value::Double(0.0)], Truth::True),
            ([Value::Real(-0.0), Value::Real(0.0)], Truth::True),
            ([list([1, 2]), list([1, 2])], Truth::True),
            ([list([1, 2]), list([2, 1])], Truth::False),
            ([list([1, 1]), list([1])], Truth::False),
            ([list([1]), list([1, 1])], Truth::False),
            ([text("Ada"), text("ada")], Truth::False),
            (
                [Value::Label(STATUS, "live"), Value::Label(STATUS, "live")],
                Truth::True,
            ),
            (
                [Value::Label(STATUS, "live"), Value::Label(STATUS, "draft")],
                Truth::False,
            ),
        ] {
            assert_eq!(decided(asked(Op::Eq), &row), is, "{row:?}");
            assert_eq!(decided(asked(Op::Ne), &row), !is, "{row:?}");
        }
    }

    #[test]
    fn a_condition_is_told_where_it_sets_a_column_beside_a_value_and_nothing_else() {
        let beside = |op, value| Node::Compare(LEFT, op, Expr::Value(value));
        let (one, text) = (|| Value::BigInt(1), || Value::Text("a".into()));
        let told = || beside(Op::Eq, one());
        let open = || beside(Op::Lt, text());
        for (place, (node, is)) in [
            (told(), true),
            (beside(Op::Gte, one()), true),
            (beside(Op::In, list([1, 2])), true),
            (beside(Op::Ne, text()), true),
            (Node::Null(RIGHT, true), true),
            (Node::Holds(LEFT), true),
            (Node::Any(vec![told(), Node::All(vec![told()])]), true),
            (Node::Not(Box::new(told())), true),
            (open(), false),
            (beside(Op::Like, text()), false),
            (beside(Op::Eq, Value::Null(SqlType::BigInt)), false),
            (asked(Op::Eq), false),
            (Node::Any(vec![told(), Node::All(vec![open()])]), false),
            (Node::Not(Box::new(open())), false),
            (Node::OfOld(Box::new(told())), false),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(ErasedCondition(node).is_told(), is, "{place}");
        }
    }

    /// No statement is sent one and no row reads one, but a row an app wrote by hand holds it.
    #[test]
    fn a_nan_is_equal_to_itself_and_above_every_number() {
        type Of = fn(f64) -> Value;
        #[expect(clippy::cast_possible_truncation, reason = "each is an f32")]
        let kinds: [Of; 2] = [Value::Double, |held| Value::Real(held as f32)];
        for of in kinds {
            let (nan, most) = (of(f64::NAN), of(f64::INFINITY));
            let list =
                |held: &Value| Value::List(&SqlType::Double, vec![most.clone(), held.clone()]);
            for (op, left, right, is) in [
                (Op::Eq, &nan, &nan, true),
                (Op::Eq, &nan, &most, false),
                (Op::Eq, &list(&nan), &list(&nan), true),
                (Op::Eq, &list(&nan), &list(&most), false),
                (Op::Gt, &nan, &most, true),
                (Op::Gt, &nan, &nan, false),
                (Op::Gte, &nan, &nan, true),
                (Op::Lt, &most, &nan, true),
                (Op::Lt, &nan, &most, false),
                (Op::Lte, &nan, &nan, true),
                (Op::In, &nan, &list(&nan), true),
                (Op::In, &nan, &list(&most), false),
            ] {
                let row = [left.clone(), right.clone()];
                assert_eq!(decided(asked(op), &row), Truth::of(is), "{row:?}");
                if op == Op::Eq {
                    assert_eq!(decided(asked(Op::Ne), &row), Truth::of(!is), "{row:?}");
                }
            }
            let row = [nan.clone(), nan];
            assert_eq!(decided(Node::Distinct(LEFT, RIGHT), &row), Truth::False);
        }
    }

    /// Each is what a collation, a document, a `Secret`'s keeper or another row says.
    #[test]
    fn what_the_row_alone_does_not_say_is_undecidable() {
        let text = |text: &str| Value::Text(text.into());
        let texts = || [text("a"), text("b")];
        let json = || Value::Json("{}".into());
        let refused = || Value::Refused(SqlType::Json, "no JSON form");
        let compared = |left: Expr| Node::Compare(left, Op::Eq, RIGHT);
        let boxed = || Box::new(LEFT);
        for (node, row) in [
            (asked(Op::Lt), texts()),
            (asked(Op::Gte), texts()),
            (asked(Op::Like), texts()),
            (asked(Op::ILike), texts()),
            (asked(Op::Lt), [Value::Bool(false), Value::Bool(true)]),
            (asked(Op::Gt), [list([1]), list([2])]),
            (asked(Op::Eq), [json(), json()]),
            (Node::Distinct(LEFT, RIGHT), [json(), json()]),
            (asked(Op::Eq), [refused(), refused()]),
            (Node::Null(LEFT, true), [refused(), refused()]),
            (asked(Op::Eq), [Value::Int(1), Value::BigInt(1)]),
            (compared(Expr::Caseless(boxed())), texts()),
            (compared(Expr::Literal(boxed())), texts()),
            (compared(Expr::Position(boxed(), boxed())), texts()),
            (compared(Expr::Written(&[""], vec![LEFT])), texts()),
            (compared(Expr::Sure(&[""], vec![LEFT])), texts()),
            (compared(Expr::Given(ColumnName::new("0"))), texts()),
            (compared(Expr::Column(ColumnName::new("7"))), texts()),
            (Node::Sure(&[""], vec![]), texts()),
            (Node::Holds(Expr::Literal(boxed())), texts()),
            (Node::OfOld(Box::new(Node::All(vec![]))), texts()),
        ] {
            assert_eq!(decided(node.clone(), &row), Truth::Undecidable, "{row:?}");
            let not = decided(Node::Not(Box::new(node.clone())), &row);
            assert_eq!(not, Truth::Undecidable, "{row:?}");
            // One side decides a pair whatever the other is.
            let beside = |other| vec![node.clone(), other, node.clone()];
            let (all, any) = (Node::All(vec![]), Node::Any(vec![]));
            assert_eq!(decided(Node::Any(beside(all)), &row), Truth::True);
            assert_eq!(decided(Node::All(beside(any)), &row), Truth::False);
        }
    }
}
