//! On-demand data at the host boundary: what a tick receives and what the game asks for.
use super::EngineRuntime;
use crate::{DataAssetReceipt, DataFile, data_assets::deferred::Tick, diagnostics::Diagnostic};

/// On-demand data as the host that reads it sees it.
pub struct DataHost<'a>(pub(super) &'a EngineRuntime);

impl DataHost<'_> {
    pub(super) fn begin_tick(&self, explicit: Option<&[DataAssetReceipt]>) -> Result<Option<Tick>, Box<Diagnostic>> {
        Tick::begin(&self.0.cells.data_assets, explicit)
            .map_err(|e| Box::new(Diagnostic::error("INPUT_DATA_ASSETS_INVALID", "Deferred data did not match its receipt", e)))
    }
    /// Bind the native host's verified content reader. It receives a declared,
    /// content-relative source only when that asset has an active request.
    /// `FILE_ARRIVING` says that the file is still on its way: it is asked for again in the next tick.
    pub fn set_reader(&self, read: impl FnMut(&str) -> Result<DataFile, String> + 'static) {
        self.0.cells.data_assets.borrow_mut().set_reader(read);
    }
    pub fn last_receipts(&self) -> Option<Vec<DataAssetReceipt>> {
        self.0.cells.data_assets.borrow().last_receipts().map(<[_]>::to_vec)
    }
    #[cfg(feature = "dev-tools")]
    pub(crate) fn recording_bound(&self) -> usize {
        // A token can complete at most once per tick. Include the longest
        // encoded receipt for each id in the debugger's admission budget.
        let assets = self.0.cells.data_assets.borrow();
        if assets.on_demand().is_empty() {
            return 0;
        }
        assets
            .decls()
            .filter(|decl| decl.on_demand)
            .map(|decl| {
                let receipt = DataAssetReceipt::Ready { id: decl.id.clone(), request: u32::MAX, sha256: "0".repeat(64) };
                serde_json::to_vec(&receipt).expect("receipt serializes").len() + 1
            })
            .sum()
    }
    pub fn request_plan(&self, session: u32, after: u32) -> Option<serde_json::Value> {
        let store = self.0.cells.data_assets.borrow();
        let deferred = store.on_demand();
        (after != deferred.revision()).then(|| {
            let requests: Vec<_> = deferred.requests().map(|(request, id)| serde_json::json!({ "id":id, "request":request })).collect();
            serde_json::json!({ "revision":deferred.revision(), "session":session, "requests":requests })
        })
    }
    /// The host fills this allocation synchronously before the next Core call.
    pub fn reserve(&self, request: u32, length: usize) -> Option<*mut u8> {
        self.0.cells.data_assets.borrow_mut().on_demand_mut().reserve(request, length)
    }
}
