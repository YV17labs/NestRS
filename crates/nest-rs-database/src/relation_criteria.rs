//! [`RelationCriteria`] — what is asked of the rows a relation finds, and of those they link to.

use crate::column_name::ColumnName;
use crate::condition::{Condition, Node};
use crate::criteria::Criteria;
use crate::order::{NullsSaid, Order, OrderBy};
use crate::relation::Related;
use crate::relation_kind::AskedBy;
use crate::value::Value;

/// What is asked of the rows a relation finds, those it reaches or the links to them, and where they are
/// links, of the row each points to.
#[derive(Clone)]
pub struct RelationCriteria {
    pub(crate) found: Criteria,
    /// The column by which a link points to the row it reaches: none where a relation finds that one itself.
    pub(crate) link: Option<ColumnName>,
    /// What is asked of the row a link points to.
    pub(crate) reached: Criteria,
}

impl RelationCriteria {
    pub(crate) const fn new(link: Option<ColumnName>) -> Self {
        Self {
            found: Criteria::new(),
            link,
            reached: Criteria::new(),
        }
    }

    /// The rows that meet `condition` too.
    pub fn filter<K: AskedBy<X, By>, X, By>(&mut self, condition: Condition<X>) {
        self.filter_if::<K, X, By>(Some(condition));
    }

    /// The same where a condition is said, and else a note that none was.
    pub(crate) fn filter_if<K: AskedBy<X, By>, X, By>(&mut self, condition: Option<Condition<X>>) {
        match self.apart::<K, X, By>() {
            Some(_) => self.reached.filter_if(condition),
            None => self.found.filter_if(condition),
        }
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key.
    pub fn order_by<K: AskedBy<X, By>, X, By, N: NullsSaid>(&mut self, order: OrderBy<X, N>) {
        let mut order = Order::from(order);
        if let Some(link) = self.apart::<K, X, By>() {
            order.by = Related::linked::<K::To>(link, Criteria::new()).value(order.by);
        }
        self.found.ordered(order);
    }

    /// Whether a row it finds meets `condition`, or, of a link, the row it points to.
    pub(crate) fn node<K: AskedBy<X, By>, X, By>(&self, condition: Condition<X>) -> Node {
        let Some(link) = self.apart::<K, X, By>() else {
            return condition.node;
        };
        let mut reached = Related::linked::<K::To>(link, Criteria::new());
        reached.asked.filter(condition);
        Node::Related(Box::new(reached))
    }

    /// The columns it holds the links it finds to one value each in, and whether it asks nothing more, of them
    /// nor of the rows they point to: an order asks nothing.
    pub(crate) fn pinned(&self) -> (Vec<(ColumnName, Value)>, bool) {
        let (found, reached) = (&self.found, &self.reached);
        let conditions = found.conditions.iter();
        let mut alone = conditions.clone().all(Node::pins_alone)
            && reached.conditions.is_empty()
            && !(found.counts_off() || found.left_out || reached.left_out);
        let (mut said, mut pinned) = (Vec::new(), Vec::<(ColumnName, Value)>::new());
        conditions.for_each(|condition| condition.pins(&mut said, &mut Vec::new()));
        for (column, value) in said {
            match pinned.iter().find(|(held, _)| *held == column) {
                None => pinned.push((column, value)),
                Some((_, held)) => alone &= *held == value,
            }
        }
        (pinned, alone)
    }

    /// What is asked of the rows it reaches.
    pub(crate) fn of_reached(&mut self) -> &mut Criteria {
        match self.link {
            Some(_) => &mut self.reached,
            None => &mut self.found,
        }
    }

    /// The same, and what `said` asks where they are used: its orders come first.
    pub(crate) fn at_use(&mut self, said: Self) {
        self.found.at_use(said.found);
        self.reached.at_use(said.reached);
    }

    /// The column by which each row it finds points to one of `X`, where it is a link and `X` is not.
    fn apart<K: AskedBy<X, By>, X, By>(&self) -> Option<ColumnName> {
        self.link.filter(|_| !<K as AskedBy<X, By>>::LINK)
    }
}
