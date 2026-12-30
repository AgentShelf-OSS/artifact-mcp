//! Admission control for live viewer streams.
//!
//! Admission is all-or-nothing and atomic: one lock covers the check of every
//! limit and the increment of every counter, so concurrent requests cannot
//! overshoot. A stream holds a [`CapacityGuard`] for its whole lifetime; the
//! guard releases exactly the slots taken at admission, under the organization
//! and viewer captured then, when the stream is dropped for any reason.
//! Entries that reach zero are removed, so the maps stay bounded by the
//! number of live streams.

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::config::LiveDataLimits;

/// Who a stream belongs to for admission: the artifact's current owner
/// organization and, when known, the verified viewer's email (lowercased).
/// Both come from authorization, never from request headers or query data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamAdmission {
    pub org: String,
    pub viewer: Option<String>,
}

impl StreamAdmission {
    pub fn new(org: impl Into<String>, viewer: Option<String>) -> Self {
        Self {
            org: org.into(),
            viewer: viewer.and_then(normalize_viewer),
        }
    }

    pub fn org_only(org: impl Into<String>) -> Self {
        Self {
            org: org.into(),
            viewer: None,
        }
    }
}

/// The limit that rejected a stream, most specific first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityLimit {
    Viewer,
    Org,
    Total,
}

impl CapacityLimit {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Org => "org",
            Self::Total => "total",
        }
    }
}

fn normalize_viewer(viewer: String) -> Option<String> {
    let lowered = viewer.to_ascii_lowercase();
    (!lowered.is_empty()).then_some(lowered)
}

#[derive(Default)]
struct Counts {
    total: usize,
    orgs: HashMap<String, usize>,
    viewers: HashMap<String, usize>,
}

struct Shared {
    counts: Mutex<Counts>,
    admitted: AtomicU64,
    rejected: [AtomicU64; 3],
    released: AtomicU64,
}

fn lock(counts: &Mutex<Counts>) -> std::sync::MutexGuard<'_, Counts> {
    counts
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Live-stream admission counters and metrics for one broker.
#[derive(Clone)]
pub struct StreamCapacity {
    limits: LiveDataLimits,
    shared: Arc<Shared>,
}

impl StreamCapacity {
    #[must_use]
    pub fn new(limits: LiveDataLimits) -> Self {
        Self {
            limits,
            shared: Arc::new(Shared {
                counts: Mutex::new(Counts::default()),
                admitted: AtomicU64::new(0),
                rejected: [const { AtomicU64::new(0) }; 3],
                released: AtomicU64::new(0),
            }),
        }
    }

    /// Take all slots for `admission`, or none. Checking viewer, then
    /// organization, then total reports the most specific limit reached.
    pub fn acquire(&self, admission: &StreamAdmission) -> Result<CapacityGuard, CapacityLimit> {
        let viewer = admission.viewer.clone().and_then(normalize_viewer);
        let mut counts = lock(&self.shared.counts);
        let rejected = if viewer.as_ref().is_some_and(|viewer| {
            counts.viewers.get(viewer).copied().unwrap_or_default()
                >= self.limits.max_streams_per_viewer
        }) {
            Some(CapacityLimit::Viewer)
        } else if counts.orgs.get(&admission.org).copied().unwrap_or_default()
            >= self.limits.max_streams_per_org
        {
            Some(CapacityLimit::Org)
        } else if counts.total >= self.limits.max_streams {
            Some(CapacityLimit::Total)
        } else {
            None
        };
        if let Some(limit) = rejected {
            self.shared.rejected[limit as usize].fetch_add(1, Ordering::Relaxed);
            return Err(limit);
        }
        counts.total += 1;
        *counts.orgs.entry(admission.org.clone()).or_default() += 1;
        if let Some(viewer) = &viewer {
            *counts.viewers.entry(viewer.clone()).or_default() += 1;
        }
        self.shared.admitted.fetch_add(1, Ordering::Relaxed);
        Ok(CapacityGuard {
            shared: Arc::clone(&self.shared),
            org: admission.org.clone(),
            viewer,
        })
    }

    /// Prometheus exposition for `/metrics`. Carries no organization, viewer,
    /// email, or other identity in any label.
    #[must_use]
    pub fn render_prometheus(&self) -> String {
        let active = lock(&self.shared.counts).total;
        let rejected = self
            .shared
            .rejected
            .iter()
            .map(|counter| counter.load(Ordering::Relaxed))
            .collect::<Vec<_>>();
        let mut out = String::new();
        out.push_str("# HELP artifact_mcp_live_data_streams_active Live-data viewer streams currently admitted.\n");
        out.push_str("# TYPE artifact_mcp_live_data_streams_active gauge\n");
        out.push_str(&format!("artifact_mcp_live_data_streams_active {active}\n"));
        out.push_str("# HELP artifact_mcp_live_data_streams_admitted_total Live-data viewer streams admitted.\n");
        out.push_str("# TYPE artifact_mcp_live_data_streams_admitted_total counter\n");
        out.push_str(&format!(
            "artifact_mcp_live_data_streams_admitted_total {}\n",
            self.shared.admitted.load(Ordering::Relaxed)
        ));
        out.push_str("# HELP artifact_mcp_live_data_streams_rejected_total Live-data viewer streams rejected by a capacity limit.\n");
        out.push_str("# TYPE artifact_mcp_live_data_streams_rejected_total counter\n");
        for (limit, count) in [
            (CapacityLimit::Viewer, rejected[0]),
            (CapacityLimit::Org, rejected[1]),
            (CapacityLimit::Total, rejected[2]),
        ] {
            out.push_str(&format!(
                "artifact_mcp_live_data_streams_rejected_total{{limit=\"{}\"}} {count}\n",
                limit.label()
            ));
        }
        out.push_str("# HELP artifact_mcp_live_data_streams_released_total Live-data viewer streams whose slots were released.\n");
        out.push_str("# TYPE artifact_mcp_live_data_streams_released_total counter\n");
        out.push_str(&format!(
            "artifact_mcp_live_data_streams_released_total {}\n",
            self.shared.released.load(Ordering::Relaxed)
        ));
        out
    }
}

/// Holds the slots taken by one admitted stream until it ends.
pub struct CapacityGuard {
    shared: Arc<Shared>,
    org: String,
    viewer: Option<String>,
}

fn release_one(map: &mut HashMap<String, usize>, key: &str) {
    if let Some(count) = map.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            map.remove(key);
        }
    }
}

impl Drop for CapacityGuard {
    fn drop(&mut self) {
        let mut counts = lock(&self.shared.counts);
        counts.total = counts.total.saturating_sub(1);
        release_one(&mut counts.orgs, &self.org);
        if let Some(viewer) = &self.viewer {
            release_one(&mut counts.viewers, viewer);
        }
        self.shared.released.fetch_add(1, Ordering::Relaxed);
    }
}

impl fmt::Debug for CapacityGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Deliberately omits the organization and viewer identity.
        f.debug_struct("CapacityGuard").finish_non_exhaustive()
    }
}
