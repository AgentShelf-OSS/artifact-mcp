//! Origin-side request admission controls.
//!
//! The facade preserves the existing ingress API while cohesive implementation modules keep
//! request admission, stateful limits, and streamed body handling independently navigable.

// A desktop gallery row loads three previews. Keep the image requests bounded
// independently at both admission stages so scrolling cannot starve the viewer.
const fn thumbnail_limit(read_limit: u64) -> u64 {
    read_limit.saturating_mul(3)
}

mod body;
mod middleware;
mod state;

pub use body::{
    BodyReadError, body_error_response, complexity_response, discard_body_bounded,
    read_body_limited, validate_json_complexity,
};
pub use middleware::{admit, mcp_admission_response, peer_addr};
pub use state::{
    IngressMetrics, IngressState, McpCost, McpRequestPermit, RenderQueuePressure, ViewerCost,
};

#[cfg(test)]
mod tests;
