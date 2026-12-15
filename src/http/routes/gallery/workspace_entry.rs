use crate::model::{ArtifactId, OrgArtifacts};

/// The newest visible artifact, with the same stable ID order as the native library.
pub(super) fn studio_entry(sections: &[OrgArtifacts]) -> Option<&ArtifactId> {
    sections
        .iter()
        .flat_map(|section| &section.items)
        .filter(|item| !item.hidden)
        .min_by(|left, right| {
            right
                .updated_at
                .0
                .cmp(&left.updated_at.0)
                .then_with(|| left.id.cmp(&right.id))
        })
        .map(|item| &item.id)
}
