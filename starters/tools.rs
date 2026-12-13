//! Publishable internal-tool examples. Each is a self-contained HTML document.

use super::super::{BodyRegistration, EmbeddedFile, StarterBody};

macro_rules! tool {
    ($slug:literal) => {
        BodyRegistration {
            slug: $slug,
            body: StarterBody::Single(EmbeddedFile {
                path: "index.html",
                content: include_str!(concat!($slug, "/index.html")),
            }),
        }
    };
}

pub(super) const BODIES: &[BodyRegistration] = &[
    tool!("kanban-tracker"),
    tool!("request-queue"),
    tool!("retro-board"),
    tool!("ops-dashboard"),
];
