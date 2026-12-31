//! [`ErasedCondition`] — a condition whose entity its keeper knows, and not its type.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::expression::Expr;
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
}
