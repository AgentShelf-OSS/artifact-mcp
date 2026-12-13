//! Shared UTF-8 byte paging for artifact and starter reads.

use serde::Serialize;

use crate::{
    error::McpError,
    mcp::{
        args::{non_negative_integer, safe_positive_integer},
        protocol::OrderedJson,
    },
};

#[derive(Clone, Copy)]
pub(super) struct ReadPage {
    offset: u64,
    limit: u64,
}

impl ReadPage {
    pub(super) fn parse(arguments: &OrderedJson) -> Result<Self, McpError> {
        Ok(Self {
            offset: arguments
                .get("offset")
                .map(|value| non_negative_integer(value, "offset"))
                .transpose()?
                .unwrap_or(0),
            limit: arguments
                .get("limit")
                .map(|value| safe_positive_integer(value, "limit"))
                .transpose()?
                .unwrap_or(65_536),
        })
    }

    pub(super) fn slice(self, content: &[u8]) -> BytePage {
        page_utf8(content, self.offset, self.limit)
    }

    pub(super) const fn offset(self) -> u64 {
        self.offset
    }

    pub(super) const fn limit(self) -> u64 {
        self.limit
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct BytePage {
    pub(super) bytes_total: u64,
    pub(super) offset: u64,
    pub(super) bytes_returned: u64,
    pub(super) truncated: bool,
    pub(super) content: String,
}

fn page_utf8(content: &[u8], requested_offset: u64, limit: u64) -> BytePage {
    let total = content.len();
    let std::ops::Range { start: offset, end } =
        crate::model::utf8_page_range(content, requested_offset, limit);
    BytePage {
        bytes_total: u64::try_from(total).unwrap_or(u64::MAX),
        offset: u64::try_from(offset).unwrap_or(u64::MAX),
        bytes_returned: u64::try_from(end - offset).unwrap_or(u64::MAX),
        truncated: end < total,
        content: String::from_utf8_lossy(&content[offset..end]).into_owned(),
    }
}
