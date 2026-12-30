//! Capacity bounds for live-data viewer streams.
//!
//! The three limits form a hierarchy: a per-viewer limit cannot exceed the
//! per-organization limit, which cannot exceed the total. An explicitly set
//! value above its parent is a startup error. A *default* above its parent is
//! lowered to the parent instead, so a small total (say 3) yields
//! `3 / 3 / 3` rather than refusing to start.

use super::{
    EnvSource, defaults,
    parse::{invalid, positive_integer, present},
};
use crate::error::AppError;

pub const LIVE_DATA_MAX_STREAMS: &str = "LIVE_DATA_MAX_STREAMS";
pub const LIVE_DATA_MAX_STREAMS_PER_ORG: &str = "LIVE_DATA_MAX_STREAMS_PER_ORG";
pub const LIVE_DATA_MAX_STREAMS_PER_VIEWER: &str = "LIVE_DATA_MAX_STREAMS_PER_VIEWER";
/// Largest accepted value for any live-data stream limit.
pub const MAX_LIVE_DATA_STREAMS: u64 = 1024;

/// Simultaneous live viewer streams, in total, per organization, and per viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveDataLimits {
    pub max_streams: usize,
    pub max_streams_per_org: usize,
    pub max_streams_per_viewer: usize,
}

impl Default for LiveDataLimits {
    fn default() -> Self {
        Self {
            max_streams: defaults::DEFAULT_LIVE_DATA_MAX_STREAMS as usize,
            max_streams_per_org: defaults::DEFAULT_LIVE_DATA_MAX_STREAMS_PER_ORG as usize,
            max_streams_per_viewer: defaults::DEFAULT_LIVE_DATA_MAX_STREAMS_PER_VIEWER as usize,
        }
    }
}

/// Parse one bounded positive-integer limit, returning its value and whether
/// it was explicitly set (as opposed to the default).
fn bounded_limit(
    source: &dyn EnvSource,
    key: &str,
    default: u64,
) -> Result<(usize, bool), AppError> {
    let explicit = present(source, key).is_some();
    let value = positive_integer(source, key, default)?;
    if value > MAX_LIVE_DATA_STREAMS {
        return Err(invalid(
            key,
            &value.to_string(),
            &format!("a positive integer no greater than {MAX_LIVE_DATA_STREAMS}"),
        ));
    }
    Ok((value as usize, explicit))
}

impl LiveDataLimits {
    /// Parse the three live-data limits, enforcing the hierarchy described above.
    ///
    /// # Errors
    /// Returns [`AppError::Validation`] for a non-positive or unparsable value,
    /// a value above [`MAX_LIVE_DATA_STREAMS`], or an explicitly set value
    /// above its parent limit.
    pub fn from_source(source: &dyn EnvSource) -> Result<Self, AppError> {
        let (max_streams, _) = bounded_limit(
            source,
            LIVE_DATA_MAX_STREAMS,
            defaults::DEFAULT_LIVE_DATA_MAX_STREAMS,
        )?;
        let (per_org, org_explicit) = bounded_limit(
            source,
            LIVE_DATA_MAX_STREAMS_PER_ORG,
            defaults::DEFAULT_LIVE_DATA_MAX_STREAMS_PER_ORG,
        )?;
        let max_streams_per_org = if per_org > max_streams {
            if org_explicit {
                return Err(AppError::Validation(format!(
                    "{LIVE_DATA_MAX_STREAMS_PER_ORG} must not exceed {LIVE_DATA_MAX_STREAMS}"
                )));
            }
            max_streams
        } else {
            per_org
        };
        let (per_viewer, viewer_explicit) = bounded_limit(
            source,
            LIVE_DATA_MAX_STREAMS_PER_VIEWER,
            defaults::DEFAULT_LIVE_DATA_MAX_STREAMS_PER_VIEWER,
        )?;
        let max_streams_per_viewer = if per_viewer > max_streams_per_org {
            if viewer_explicit {
                return Err(AppError::Validation(format!(
                    "{LIVE_DATA_MAX_STREAMS_PER_VIEWER} must not exceed {LIVE_DATA_MAX_STREAMS_PER_ORG}"
                )));
            }
            max_streams_per_org
        } else {
            per_viewer
        };
        Ok(Self {
            max_streams,
            max_streams_per_org,
            max_streams_per_viewer,
        })
    }
}
