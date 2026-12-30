pub const MAX_SLUG_BYTES: usize = 64;

pub fn valid_slug(value: &str) -> bool {
    value.len() <= MAX_SLUG_BYTES
        && value.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "starter must use lowercase ASCII letters and digits separated by single hyphens, optionally prefixed with org: or community:, and be at most 64 bytes"
)]
pub struct InvalidStarterAttribution;

/// Validate the format of a publish attribution and return exactly the supplied text.
pub fn parse_attribution(value: &str) -> Result<&str, InvalidStarterAttribution> {
    let slug = value
        .strip_prefix("org:")
        .or_else(|| value.strip_prefix("community:"))
        .unwrap_or(value);
    if value.len() <= MAX_SLUG_BYTES && valid_slug(slug) {
        Ok(value)
    } else {
        Err(InvalidStarterAttribution)
    }
}
