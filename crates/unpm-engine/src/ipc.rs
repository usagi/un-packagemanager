//! Authenticated `unpm://` URI parsing, request validation, and deferred dispatch queue.
#![forbid(unsafe_code)]

use crate::error::{EngineError, ErrorCode};
use serde::{Deserialize, Serialize};

use std::collections::VecDeque;

pub const MAX_IPC_FRAME_BYTES: usize = 1024;
pub const MAX_DEFERRED_URIS: usize = 8;
pub const IPC_SCHEMA: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnpmUri {
    Install { product_id: String },
}

impl UnpmUri {
    pub fn product_id(&self) -> &str {
        match self {
            Self::Install { product_id } => product_id,
        }
    }
}

pub fn parse_unpm_uri(raw: &str) -> Result<UnpmUri, EngineError> {
    if raw.len() > 128
        || raw.contains(['?', '#', '@', '\\'])
        || raw.contains("..")
        || raw.bytes().any(|b| b <= 0x20 || b == 0x7f)
    {
        return Err(EngineError::new(ErrorCode::InvalidPath, "invalid unpm URI"));
    }
    let Some(id) = raw.strip_prefix("unpm://install/") else {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "unsupported unpm URI (expected unpm://install/<product-id>)",
        ));
    };
    if id.is_empty()
        || id.len() > 64
        || id.contains('/')
        || id.contains("--")
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id.as_bytes()[id.len() - 1].is_ascii_alphanumeric()
    {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "invalid product id in unpm URI",
        ));
    }
    Ok(UnpmUri::Install {
        product_id: id.to_owned(),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IpcRequest {
    pub schema: u8,
    pub token: String,
    pub uri: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcResponse {
    pub ok: bool,
    pub status: String,
    pub message: Option<String>,
}

pub fn token_hex(bytes: [u8; 32]) -> String {
    hex::encode(bytes)
}

/// Constant-time comparison for equal-length authentication tokens.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn validate_request(bytes: &[u8], expected_token: &str) -> Result<UnpmUri, EngineError> {
    if bytes.is_empty() || bytes.len() > MAX_IPC_FRAME_BYTES {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "IPC frame size out of bounds",
        ));
    }
    let req: IpcRequest = serde_json::from_slice(bytes)
        .map_err(|e| EngineError::new(ErrorCode::CorruptConfig, format!("invalid IPC JSON: {e}")))?;
    if req.schema != IPC_SCHEMA {
        return Err(EngineError::new(
            ErrorCode::UnsupportedProfile,
            "unsupported IPC schema version",
        ));
    }
    if expected_token.len() != 64 || !ct_eq(req.token.as_bytes(), expected_token.as_bytes()) {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "IPC authentication failed",
        ));
    }
    parse_unpm_uri(&req.uri)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UriDisposition {
    DispatchNow(UnpmUri),
    Deferred(UnpmUri),
    Deduplicated(UnpmUri),
    QueueFull,
}

#[derive(Clone, Debug, Default)]
pub struct DeferredUriQueue {
    queue: VecDeque<UnpmUri>,
}

impl DeferredUriQueue {
    pub fn enqueue_or_dispatch(&mut self, uri: UnpmUri, blocked: bool) -> UriDisposition {
        if !blocked {
            return UriDisposition::DispatchNow(uri);
        }
        if self
            .queue
            .iter()
            .any(|existing| existing.product_id() == uri.product_id())
        {
            return UriDisposition::Deduplicated(uri);
        }
        if self.queue.len() >= MAX_DEFERRED_URIS {
            return UriDisposition::QueueFull;
        }
        self.queue.push_back(uri.clone());
        UriDisposition::Deferred(uri)
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn peek(&self) -> Option<&UnpmUri> {
        self.queue.front()
    }

    pub fn pop_front(&mut self) -> Option<UnpmUri> {
        self.queue.pop_front()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_unpm_uri_parsing() {
        assert_eq!(
            parse_unpm_uri("unpm://install/un-agent-link").unwrap(),
            UnpmUri::Install {
                product_id: "un-agent-link".into()
            }
        );
        for bad in [
            "unpm://install/",
            "unpm://install/unvet/",
            "unpm://install/unvet/extra",
            "unpm://install/UNVET",
            "unpm://install/un--vet",
            "unpm://install/-unvet",
            "unpm://install/unvet?foo=bar",
            "unpm://install/unvet#frag",
            "unpm://other/unvet",
            "http://install/unvet",
            "unpm://install/unvet\n",
            "unpm://install/..unvet",
            "unpm://install/un\\vet",
        ] {
            assert!(parse_unpm_uri(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn authenticated_ipc_request_validation_and_ct_eq() {
        let tok = token_hex([0xAB; 32]);
        assert!(ct_eq(tok.as_bytes(), tok.as_bytes()));
        assert!(!ct_eq(tok.as_bytes(), &token_hex([0xAC; 32]).into_bytes()));
        assert!(!ct_eq(b"short", b"longer"));

        let good = serde_json::to_vec(&IpcRequest {
            schema: IPC_SCHEMA,
            token: tok.clone(),
            uri: "unpm://install/unvet".into(),
        })
        .unwrap();
        assert_eq!(
            validate_request(&good, &tok).unwrap(),
            UnpmUri::Install {
                product_id: "unvet".into()
            }
        );

        let bad_tok = serde_json::to_vec(&IpcRequest {
            schema: IPC_SCHEMA,
            token: token_hex([0xCD; 32]),
            uri: "unpm://install/unvet".into(),
        })
        .unwrap();
        assert!(validate_request(&bad_tok, &tok).is_err());

        let bad_schema = serde_json::to_vec(&IpcRequest {
            schema: 2,
            token: tok.clone(),
            uri: "unpm://install/unvet".into(),
        })
        .unwrap();
        assert!(validate_request(&bad_schema, &tok).is_err());

        let huge = vec![b' '; MAX_IPC_FRAME_BYTES + 1];
        assert!(validate_request(&huge, &tok).is_err());
    }

    #[test]
    fn deferred_uri_does_not_interrupt_busy_or_confirming() {
        let mut q = DeferredUriQueue::default();
        let u1 = UnpmUri::Install {
            product_id: "unvet".into(),
        };
        let u2 = UnpmUri::Install {
            product_id: "un-agent-link".into(),
        };
        assert_eq!(
            q.enqueue_or_dispatch(u1.clone(), true),
            UriDisposition::Deferred(u1.clone())
        );
        // Duplicate product is deduplicated without dropping u1
        assert_eq!(
            q.enqueue_or_dispatch(u1.clone(), true),
            UriDisposition::Deduplicated(u1.clone())
        );
        assert_eq!(
            q.enqueue_or_dispatch(u2.clone(), true),
            UriDisposition::Deferred(u2.clone())
        );
        assert_eq!(q.len(), 2);
        assert_eq!(q.peek(), Some(&u1));
        assert_eq!(q.pop_front(), Some(u1.clone()));
        assert_eq!(q.pop_front(), Some(u2));
        assert!(q.is_empty());

        for i in 0..MAX_DEFERRED_URIS {
            let u = UnpmUri::Install {
                product_id: format!("app-{i}"),
            };
            assert!(matches!(q.enqueue_or_dispatch(u, true), UriDisposition::Deferred(_)));
        }
        assert_eq!(
            q.enqueue_or_dispatch(
                UnpmUri::Install {
                    product_id: "overflow-app".into()
                },
                true
            ),
            UriDisposition::QueueFull
        );
        q.clear();
        assert_eq!(
            q.enqueue_or_dispatch(u1.clone(), false),
            UriDisposition::DispatchNow(u1)
        );
    }
}
