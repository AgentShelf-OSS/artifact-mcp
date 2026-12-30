//! Persistence stores integration-owned outbox envelopes and inbound contracts. This is the
//! single accepted dependency from persistence to integrations.

//! Persistence declarations frozen by U01; adapters are owned by U03 and U09–U12.

pub(crate) mod artifact_rows;
pub mod collections;
pub mod db;
pub mod discord_inbound;
pub mod discord_organization;
pub mod discussions;
pub mod feedback;
pub mod feedback_delivery;
pub mod keys;
pub mod migrations;
pub mod notifications;
pub mod oauth;
pub mod orgs;
pub mod outbox;
pub mod outbox_fanout;
pub mod push;
pub mod reactions;
pub mod shares;
pub mod state;
pub mod viewer_state_service;
pub mod views;
pub mod webhooks;
