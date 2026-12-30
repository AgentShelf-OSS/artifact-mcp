//! Owned by U01 (sol) — frozen object-safe application ports.

use std::{future::Future, pin::Pin};

pub mod admin;
pub mod artifacts;
pub mod collections;
pub mod data;
pub mod discussions;
pub mod engagement;
pub mod identity;
pub mod integrations;
pub mod oauth;
pub mod rendering;
pub mod state;

pub use admin::AdminService;
pub use artifacts::{ArtifactListScope, ArtifactPageCursor, ArtifactService};
pub use collections::CollectionService;
pub use data::DataService;
pub use discussions::{
    ArtifactDiscussionOverrideView, ArtifactDiscussionView, DiscussionConnectionView,
    DiscussionModeRequest, DiscussionOverrideRequest, DiscussionService, InertDiscussionService,
    OrganizationThreadingView,
};
pub use engagement::{EngagementService, ShareService};
pub use identity::{PublisherAuthenticator, ViewerIdentity, ViewerOrgDirectory};
pub use integrations::{HealthProbe, NotificationSink, PreviewService};
pub use rendering::PageRenderer;

/// Object-safe asynchronous return type used instead of an async-trait macro.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[cfg(any(test, feature = "test-util"))]
pub mod testing;
