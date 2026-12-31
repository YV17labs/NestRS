//! [`Declared`] — what the declaration of a relation asks of the rows it reaches.

use std::cell::RefCell;
use std::ptr;

use crate::condition::Node;
use crate::expression::Expr;
use crate::relation_criteria::RelationCriteria;
use crate::value::{SqlType, Value};

/// What a relation asks of the rows it reaches, whoever asks for them.
#[derive(Debug)]
pub struct Declared {
    /// The relation that does, after its entity: `Author.posts`.
    pub name: &'static str,
    /// What it asks.
    pub asks: fn(&mut RelationCriteria),
}

const ENDLESS: &str = "what this relation declares asks for it again, and never ends: ask its \
                       rows' columns alone";

/// Those being asked here, each by the one before it, and the last that never ended.
struct Asking {
    now: Vec<&'static Declared>,
    endless: Option<String>,
}

thread_local! {
    static ASKING: RefCell<Asking> = const {
        RefCell::new(Asking { now: Vec::new(), endless: None })
    };
}

/// One asked here until it is dropped, a filter that panics letting go of it too.
struct Asked;

impl Drop for Asked {
    fn drop(&mut self) {
        ASKING.with_borrow_mut(|asking| asking.now.pop());
    }
}

impl Declared {
    /// Ask it of `of`. One whose filter asks for it again would overflow the stack, which ends the
    /// process: that is refused where its statement is sent.
    pub(crate) fn ask(&'static self, of: &mut RelationCriteria) {
        let Some(_asked) = self.asked() else {
            let refused = Expr::Value(Value::Refused(SqlType::Bool, ENDLESS));
            return of.found.conditions.push(Node::Holds(refused));
        };
        (self.asks)(of);
    }

    fn asked(&'static self) -> Option<Asked> {
        ASKING.with_borrow_mut(|asking| {
            // Two the compiler gave one address ask one thing: within the other, neither ends.
            let same = |one: &&Declared| ptr::fn_addr_eq(one.asks, self.asks);
            if let Some(first) = asking.now.iter().position(same) {
                let ring = asking.now[first..].iter().map(|one| one.name);
                let ring: Vec<_> = ring.chain([self.name]).collect();
                asking.endless = Some(ring.join(" asks "));
                return None;
            }
            asking.now.push(self);
            Some(Asked)
        })
    }

    /// The relations that ask for one another without end where it is asked, where some do:
    /// `Room.doors asks Room.doors`.
    pub(crate) fn endless(&'static self) -> Option<String> {
        ASKING.with_borrow_mut(|asking| asking.endless = None);
        self.ask(&mut RelationCriteria::new(None));
        ASKING.with_borrow_mut(|asking| asking.endless.take())
    }
}
