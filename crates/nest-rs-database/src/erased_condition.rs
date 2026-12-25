//! [`ErasedCondition`] — a condition whose entity its keeper knows, and not its type.

use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::expression::Expr;
use crate::value::Value;

/// What a row meets, its entity said beside it: an ability keeps one for each of the entities
/// its rules name.
#[derive(Clone)]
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
        let nodes = conditions.into_iter().map(|condition| condition.0);
        let mut nodes: Vec<Node> = nodes.filter(|node| !node.is_always()).collect();
        Self(match nodes.len() {
            1 => nodes.remove(0),
            _ => Node::All(nodes),
        })
    }

    /// The one a row meets by meeting any of `conditions`.
    pub fn any(conditions: Vec<Self>) -> Self {
        let nodes = conditions.into_iter().map(|condition| condition.0);
        let mut nodes: Vec<Node> = nodes.collect();
        Self(match nodes.len() {
            1 => nodes.remove(0),
            _ => Node::Any(nodes),
        })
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

    /// The columns of its row it reads, but in `old`.
    pub fn columns(&self) -> Vec<ColumnName> {
        let mut columns = Vec::new();
        self.0.columns(&mut columns);
        columns
    }

    /// The columns a row meeting it holds one value in, `pinned` with it, and in `other` those
    /// it asks anything else of.
    pub fn pins(&self, pinned: &mut Vec<(ColumnName, Value)>, other: &mut Vec<ColumnName>) {
        self.0.pins(pinned, other);
    }
}

impl Node {
    fn is_always(&self) -> bool {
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

    fn columns(&self, columns: &mut Vec<ColumnName>) {
        match self {
            Self::Compare(left, _, right) | Self::Distinct(left, right) => {
                left.columns(columns);
                right.columns(columns);
            }
            Self::Null(held, _) | Self::Holds(held) => held.columns(columns),
            Self::All(nodes) | Self::Any(nodes) => {
                nodes.iter().for_each(|node| node.columns(columns));
            }
            Self::Not(node) => node.columns(columns),
            Self::Related(related) => columns.push(related.key),
            // Not the row they are asked of.
            Self::OfOld(_) => {}
        }
    }

    fn pins(&self, pinned: &mut Vec<(ColumnName, Value)>, other: &mut Vec<ColumnName>) {
        match self {
            Self::Compare(Expr::Column(column), Op::Eq, Expr::Value(value)) => {
                pinned.push((*column, value.clone()));
            }
            Self::All(nodes) => {
                let pins = |held: &ColumnName| {
                    nodes.iter().any(|node| {
                        matches!(node, Self::Compare(Expr::Column(column), Op::Eq, Expr::Value(_))
                            if column == held)
                    })
                };
                for node in nodes {
                    // What a group's equality adds: a value is no null.
                    if !matches!(node, Self::Null(Expr::Column(column), false) if pins(column)) {
                        node.pins(pinned, other);
                    }
                }
            }
            // The row its key points to is asked of, and not the key.
            Self::Related(_) => {}
            constrained => constrained.columns(other),
        }
    }
}
