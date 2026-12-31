use nest_rs_core::__private::Pending;

#[cfg(feature = "postgres")]
use crate::readable_rows::ReadableRows;

/// What the database said of the rows reached in a unit, or in a block of one that can be undone: known
/// in it at once. What it opens in is told each refusal as it is heard, and the rest once it is kept.
#[derive(Clone, Default)]
pub(crate) struct BlockNotes {
    #[cfg(feature = "postgres")]
    readable: std::sync::Arc<ReadableRows>,
}

impl BlockNotes {
    /// Add them to what the block runs under, over those of what it opens in, which runs here.
    pub(crate) fn open(&self, added: &mut Pending) {
        #[cfg(feature = "postgres")]
        added.attach(ReadableRows::opened(&self.readable));
        #[cfg(not(feature = "postgres"))]
        let _ = added;
    }

    /// Hand them to what the block opened in where it is `kept`, or forget them.
    pub(crate) fn settle(&self, kept: bool) {
        #[cfg(feature = "postgres")]
        self.readable.settle(kept);
        #[cfg(not(feature = "postgres"))]
        let _ = kept;
    }
}
