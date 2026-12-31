//! [`Subquery`] — a select another statement writes inside itself.

use std::borrow::Cow;
use std::sync::Arc;

use crate::asked_columns::AskedColumns;
use crate::condition::{Condition, Node};
use crate::criteria::{Criteria, LEFT_OUT, Member};
use crate::entity::EntityInfo;
use crate::expression::Expr;
use crate::row_filter::RowFilter;
use crate::sql::Sql;

/// The rows of an entity its caller reaches in the unit running here, of which a select asks the
/// columns beside it: none where they may not ask it.
pub type OfCaller = dyn Fn(&'static EntityInfo, &AskedColumns) -> Option<RowFilter> + Send + Sync;

/// A select of one value a row, which the statement asking it writes inside itself. Whose rows it
/// reads is its own to say, and read off the unit that statement runs in.
#[derive(Clone)]
pub struct Subquery {
    pub(crate) entity: &'static EntityInfo,
    pub(crate) asked: Criteria,
    /// What it asks of them group by group, or all together, in the place of a value of each.
    pub(crate) groups: Option<Box<Criteria>>,
    deleted: bool,
    /// What holds its rows to its caller, and none where it reads everyone's.
    caller: Option<Arc<OfCaller>>,
}

const OF_A_RULE: &str = "a rule says whose a row is, so a select it asks reads everyone's: write \
                         `Repo::<Member>::unscoped()`";

const COUNTED: &str = "a rule asks no select that counts its rows off, or adds them up: deleting one of \
                       them would open what it closes. Look for a value among every row, `.is_in(…)`";

const UNASKED: &str = "its caller may not ask this of the rows it reads, and was not refused it";

impl Subquery {
    /// The values `asked` chooses of the rows of `entity`, or what `groups` asks of them, those a
    /// soft delete stamped among them where `deleted`.
    pub fn new(
        entity: &'static EntityInfo,
        asked: Criteria,
        groups: Option<Box<Criteria>>,
        deleted: bool,
        caller: Option<Arc<OfCaller>>,
    ) -> Self {
        Self {
            entity,
            asked,
            groups,
            deleted,
            caller,
        }
    }

    /// That `held`, which may be null where `nullable`, is one of the values it answers, as of a list
    /// of them: unknown where it is null, but of none. One that is computed may be, whatever its type
    /// says.
    pub fn holds<E>(self, held: Expr, nullable: bool) -> Condition<E> {
        let nullable = nullable || held.plain().is_none();
        Condition::new(Node::Among(held, nullable, Box::new(self)))
    }

    /// The one value it answers.
    pub fn value(self) -> Expr {
        Expr::Select(Box::new(self))
    }

    /// What it asks for of each row, or of each group.
    fn each(&self) -> &Criteria {
        self.groups.as_deref().unwrap_or(&self.asked)
    }

    /// What each row it answers holds.
    pub(crate) fn answered(&self) -> Cow<'_, [Member]> {
        self.each().answered(self.entity)
    }

    /// Whether it answers its rows whole.
    pub(crate) fn is_whole(&self) -> bool {
        !self.each().chosen
    }

    /// Which rows it reads in the statement `sql` is, or why it is never sent.
    pub(crate) fn filter(&self, sql: &Sql) -> Result<RowFilter, &'static str> {
        if sql.is_found_by() && self.asked.left_out {
            return Err(LEFT_OUT);
        }
        if sql.is_ruled() && (self.groups.is_some() || self.asked.counts_off()) {
            return Err(COUNTED);
        }
        let filter = match &self.caller {
            None => RowFilter::unscoped(),
            Some(_) if sql.is_ruled() => return Err(OF_A_RULE),
            Some(caller) => {
                let mut columns = AskedColumns::default();
                self.asks(&mut columns);
                caller(self.entity, &columns).ok_or(UNASKED)?
            }
        };
        // A soft delete of a row a rule bars by would lift the bar.
        Ok(match self.deleted || sql.bars() {
            true => filter.with_deleted(),
            false => filter,
        })
    }

    /// Whether the value it answers is a text in lower case, as is whatever it is compared with.
    pub(crate) fn is_caseless(&self) -> bool {
        self.each().is_caseless()
    }

    /// Whether its rows are counted off, or fenced: nothing is said after them.
    pub(crate) fn is_bounded(&self) -> bool {
        self.each().counts_off() || self.answered().iter().any(Member::can_fail)
    }

    /// Whether asking it may fail.
    pub(crate) fn can_fail(&self) -> bool {
        self.asked.can_fail() || self.groups.as_deref().is_some_and(Criteria::can_fail)
    }

    /// Say in `columns` those it asks of its caller, where it reads their rows.
    pub(crate) fn asks(&self, columns: &mut AskedColumns) {
        columns.asked_of(self.entity, self.caller.is_some(), |columns| {
            for asked in [Some(&self.asked), self.groups.as_deref()]
                .into_iter()
                .flatten()
            {
                asked.asks(self.entity, columns);
            }
        });
    }

    /// The same, and those `union`, which it is a side of, asks: of its rows, where it answers them
    /// whole, and by a select of its own whatever it answers.
    pub(crate) fn asks_with(&self, union: &Criteria, columns: &mut AskedColumns) {
        self.asks(columns);
        let caller = self.caller.is_some() && self.is_whole();
        columns.asked_of(self.entity, caller, |columns| {
            union.asks(self.entity, columns);
        });
    }
}

/// Two of a caller's rows are one where one was cloned from the other.
impl PartialEq for Subquery {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            entity,
            asked,
            groups,
            deleted,
            caller,
        } = other;
        let whose = match (&self.caller, caller) {
            (None, None) => true,
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            _ => false,
        };
        whose
            && self.entity.id == entity.id
            && self.deleted == *deleted
            && self.asked == *asked
            && self.groups == *groups
    }
}
