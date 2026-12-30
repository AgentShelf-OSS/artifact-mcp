//! Organization display-name validation.

use crate::error::AppError;

// Compatibility path: the JavaScript whitespace rule lives in `model::text`.
// New code imports it from there.
pub use crate::model::text::{is_js_whitespace, js_trim};

pub fn normalize_display_name(value: &str) -> Result<String, AppError> {
    if value.chars().any(char::is_control) || js_trim(value).chars().count() > 40 {
        return Err(AppError::Validation(
            "display_name must be a single line of at most 40 characters.".into(),
        ));
    }
    Ok(js_trim(value).to_owned())
}
