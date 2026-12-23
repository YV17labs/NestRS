use std::sync::Arc;

use serde_json::Value;

use crate::{Jobs, PushReceipt};

/// Told of each job a handle pushed, with the payload pushed: once the job is
/// filed, so after the commit of the unit it was pushed in and never on a
/// rollback.
pub type PushRecorder = Arc<dyn Fn(&PushReceipt, &Value) + Send + Sync>;

/// Seat `recorder` on `jobs` and every handle sharing its backend by clone,
/// answering `false` where one is seated already, which is kept.
pub fn set_push_recorder(jobs: &Jobs, recorder: PushRecorder) -> bool {
    jobs.recorder().set(recorder).is_ok()
}

/// What one push tells: its payloads, copied before the seal takes them.
pub(crate) struct Recording {
    recorder: PushRecorder,
    payloads: Vec<Value>,
}

impl Recording {
    /// `None`, and nothing copied, where no recorder is seated.
    pub(crate) fn of(recorder: Option<&PushRecorder>, payloads: &[Value]) -> Option<Self> {
        recorder.map(|recorder| Self {
            recorder: Arc::clone(recorder),
            payloads: payloads.to_vec(),
        })
    }

    /// Tell the jobs `receipts` names, the first of them the `from`th pushed.
    pub(crate) fn tell(&self, from: usize, receipts: &[PushReceipt]) {
        for (receipt, payload) in receipts.iter().zip(self.payloads.iter().skip(from)) {
            (self.recorder)(receipt, payload);
        }
    }

    /// [`tell`](Self::tell) every job once the ambient unit committed.
    pub(crate) async fn tell_after_commit(self, receipts: Vec<PushReceipt>) {
        nest_rs_database::after_commit(async move { self.tell(0, &receipts) }).await;
    }
}
