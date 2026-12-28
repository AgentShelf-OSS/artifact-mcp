//! Publishable document files. Register each finished body here explicitly.

#[cfg(test)]
#[path = "../src/starters/document_tests.rs"]
mod document_tests;

use super::super::{BodyRegistration, EmbeddedFile, StarterBody};

pub(super) const BODIES: &[BodyRegistration] = &[
    BodyRegistration {
        slug: "decision-brief",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("decision-brief/index.html"),
        }),
    },
    BodyRegistration {
        slug: "report-audit",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("report-audit/index.html"),
        }),
    },
    BodyRegistration {
        slug: "dashboard-snapshot",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("dashboard-snapshot/index.html"),
        }),
    },
    BodyRegistration {
        slug: "quote-proposal",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("quote-proposal/index.html"),
        }),
    },
    BodyRegistration {
        slug: "guide-runbook",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("guide-runbook/index.html"),
        }),
    },
    BodyRegistration {
        slug: "story-themed-ereader",
        body: StarterBody::Single(EmbeddedFile {
            path: "index.html",
            content: include_str!("story-themed-ereader/index.html"),
        }),
    },
];
