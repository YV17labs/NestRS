//! [`Loading`] — what a relation reaches from rows at hand, about to be read.

use std::sync::Arc;

use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::loadable::Loadable;
use crate::loaded_rows::{Follow, Following};
use crate::read_as::ReadAs;
use crate::relation::Relation;
use crate::relation_kind::RelationKind;
use crate::row_filter::RowFilter;
use crate::row_reader::RowReader;
use crate::statement::{Binding, RelatedAt, Statement};

/// What a relation adds to each of the rows `L`, an `N`, about to be read.
pub struct Loading<L, N> {
    rows: L,
    follow: Follow,
    read: ReadAs<N>,
    /// What says of each of them that it holds nothing but what is read here.
    bound: Binding,
}

impl<N, L: Loadable<N>> Loading<L, N> {
    /// What `relation` reaches from `rows` and `filter` does.
    pub fn new<K, R>(rows: L, relation: Relation<L::Of, K, R>, filter: RowFilter) -> Self
    where
        K: RelationKind<Added<R> = N>,
        R: Send + 'static,
    {
        let held = rows.held(relation.held());
        let (related, read) = relation.parted();
        let mut bound = Binding::of(<L::Of as Entity>::info());
        bound.related.push(RelatedAt::Apart {
            place: 0,
            keyed: false,
        });
        Self {
            rows,
            follow: Follow::new(related, filter, held.iter()),
            read: K::added(read),
            bound,
        }
    }

    /// The statement it sends: none where no row holds a key, or its reader reads nothing there.
    pub fn statement(&self) -> Option<&Statement> {
        self.follow.sent().map(Arc::as_ref)
    }

    /// The rows, where no statement is sent.
    pub fn unsent(self) -> Result<L::Loaded, EngineError> {
        let (follow, loaded) = self.parted();
        loaded(follow.answered(Vec::new(), Vec::new())?)
    }

    /// What is asked for the rows, and what they are once it is answered.
    pub(crate) fn parted(
        self,
    ) -> (
        Follow,
        impl FnOnce(Following) -> Result<L::Loaded, EngineError>,
    ) {
        let Self {
            rows,
            follow,
            read,
            bound,
        } = self;
        let loaded = move |following| {
            let (mut apart, mut row) = ([following], 0);
            rows.loaded(|| {
                let mut reader = RowReader::new(&bound, (row, &mut []), &mut apart, false);
                row += 1;
                read.read(&mut reader)
            })
        };
        (follow, loaded)
    }
}
