//! Named, tenant-scoped live sources. Credentials and network URLs stay in the server.
//!
//! `DataBroker` is one struct whose `impl` blocks live in the submodules by concern:
//! registry loading, managed-source administration, bindings, the outbound HTTP transport,
//! the push event store, and viewer streams. HTTP and MCP callers reach it through
//! [`crate::ports::data::DataService`].
mod bindings;
mod capacity;
mod error;
mod events;
pub use error::DataError;
#[cfg(test)]
pub(crate) use error::error_cases;
mod managed;
mod registry;
mod service;
mod stream;
mod transport;
mod types;
mod validate;

pub use bindings::PreparedBindings;
pub(crate) use bindings::{apply_bindings_in_transaction, bindings_audit_event};
pub use capacity::{CapacityLimit, StreamAdmission, StreamCapacity};
pub use types::{
    Binding, BindingManifest, DataEnvelope, Event, ImpactArtifact, OperationConfig, ParamConfig,
    PublicSource, RequestedSubscription, SourceConfig, SourceHealth, SourceView,
    SubscriptionConfig, TestResult,
};

use crate::persistence::db::DbPool;
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, RwLock, mpsc};

pub const MAX_SOURCES: usize = 32;
pub const MAX_BINDINGS: usize = 8;
pub const MAX_EVENTS: usize = 1000;
const MAX_BYTES: usize = 1024 * 1024;
/// Largest amount of queued JSON, in bytes, one viewer stream may hold,
/// alongside the 32-envelope queue bound in `stream`. An envelope whose
/// JSON is larger than this counts as the whole bound and is sent alone.
pub const MAX_STREAM_BYTES: usize = 4 * 1024 * 1024;
/// Longest quiet gap allowed between two lines of a streaming upstream.
const STREAM_IDLE: Duration = Duration::from_secs(30);
/// Largest serialized JSON body a POST operation may send upstream.
const MAX_POST_BODY: usize = 64 * 1024;
#[derive(Default)]
struct Memory {
    /// `(org, manifest, min_revision)`; `min_revision` is always 0
    /// here because the memory store has no publication revision.
    bindings: HashMap<String, (String, BindingManifest, u64)>,
    snapshots: HashMap<(String, String, String), (u64, Value)>,
    events: HashMap<(String, String, String), Vec<Event>>,
}
#[derive(Clone)]
pub struct DataBroker {
    pub sources: Arc<BTreeMap<String, SourceConfig>>,
    headers: Arc<BTreeMap<String, HeaderMap>>,
    client: reqwest::Client,
    memory: Arc<RwLock<Memory>>,
    /// Serializes binding and source changes and producer writes.
    ///
    /// Lock order: this write lock first, then the lifecycle gate, then a pooled
    /// connection. [`PreparedBindings`] holds this lock across the lifecycle gate
    /// wait; nothing takes this lock while it holds the gate.
    writes: Arc<Mutex<()>>,
    capacity: StreamCapacity,
    pub pool: Option<DbPool>,
    health: Arc<RwLock<BTreeMap<String, SourceHealth>>>,
    audit_key: Arc<std::sync::RwLock<Option<[u8; 32]>>>,
}
/// One envelope waiting in a viewer stream's queue. The owned
/// semaphore permits hold this envelope's share of
/// [`MAX_STREAM_BYTES`] until the envelope is dropped, and `json` is
/// its serialized form, so the route writes it without serializing
/// the envelope a second time.
pub struct QueuedEnvelope {
    pub envelope: DataEnvelope,
    pub json: String,
    pub permits: tokio::sync::OwnedSemaphorePermit,
}
pub struct DataStream {
    _capacity_guard: capacity::CapacityGuard,
    pub receiver: mpsc::Receiver<QueuedEnvelope>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl std::fmt::Debug for DataStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataStream").finish_non_exhaustive()
    }
}
impl Drop for DataStream {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
impl DataBroker {
    pub fn empty() -> Self {
        Self {
            sources: Arc::new(BTreeMap::new()),
            headers: Arc::new(BTreeMap::new()),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .build()
                .expect("HTTP client"),
            memory: Arc::new(RwLock::new(Memory::default())),
            writes: Arc::new(Mutex::new(())),
            capacity: StreamCapacity::new(crate::config::LiveDataLimits::default()),
            pool: None,
            health: Arc::new(RwLock::new(BTreeMap::new())),
            audit_key: Arc::new(std::sync::RwLock::new(None)),
        }
    }
    /// Apply configured live-data capacity bounds, replacing the defaults.
    #[must_use]
    pub fn with_live_data_limits(mut self, limits: crate::config::LiveDataLimits) -> Self {
        self.capacity = StreamCapacity::new(limits);
        self
    }

    /// Prometheus exposition for live-data stream admission.
    #[must_use]
    pub fn render_prometheus(&self) -> String {
        self.capacity.render_prometheus()
    }

    pub fn with_pool(mut self, pool: DbPool) -> Self {
        self.pool = Some(pool);
        self
    }
    pub fn with_audit_key(self, key: [u8; 32]) -> Self {
        if let Ok(mut slot) = self.audit_key.write() {
            *slot = Some(key);
        }
        self
    }
    fn audit_key(&self) -> Result<[u8; 32], DataError> {
        self.audit_key
            .read()
            .ok()
            .and_then(|slot| *slot)
            .ok_or(DataError::Unavailable)
    }
}
