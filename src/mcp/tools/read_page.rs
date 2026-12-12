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
    let requested = usize::try_from(requested_offset).unwrap_or(usize::MAX);
    let mut offset = requested.min(total);
    while offset < total && content[offset] & 0xc0 == 0x80 {
        offset += 1;
    }

    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut end = offset.saturating_add(limit).min(total);
    while end > offset && end < total && content[end] & 0xc0 == 0x80 {
        end -= 1;
    }

    BytePage {
        bytes_total: u64::try_from(total).unwrap_or(u64::MAX),
        offset: u64::try_from(offset).unwrap_or(u64::MAX),
        bytes_returned: u64::try_from(end - offset).unwrap_or(u64::MAX),
        truncated: end < total,
        content: String::from_utf8_lossy(&content[offset..end]).into_owned(),
    }
}
