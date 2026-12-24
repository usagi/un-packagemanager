//! Per-product update feed state machine with generation guards.
use crate::error::{EngineError, ErrorCode};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedState {
    #[default]
    Unverified,
    Checking,
    Ready,
    Failed,
}

#[derive(Clone, Debug)]
pub struct ProductFeed<T> {
    pub seq: u64,
    pub state: FeedState,
    pub offers: Vec<T>,
    pub error: Option<String>,
}

impl<T> Default for ProductFeed<T> {
    fn default() -> Self {
        Self {
            seq: 0,
            state: FeedState::Unverified,
            offers: Vec::new(),
            error: None,
        }
    }
}

/// Apply a fetched feed result only if `seq` matches the active generation.
pub fn apply_product_feed<T>(
    feeds: &mut HashMap<String, ProductFeed<T>>,
    product_id: &str,
    seq: u64,
    result: Result<Vec<T>, String>,
) -> bool {
    let Some(entry) = feeds.get_mut(product_id) else {
        return false;
    };
    if entry.seq != seq {
        return false;
    }
    match result {
        Ok(offers) => {
            entry.state = FeedState::Ready;
            entry.offers = offers;
            entry.error = None;
        }
        Err(err) => {
            entry.state = FeedState::Failed;
            entry.offers.clear();
            entry.error = Some(err);
        }
    }
    true
}

/// Validate an HTTP status code and surface structured rate-limit details for 403/429.
pub fn check_http_status(status: u16, retry_after: Option<&str>) -> Result<(), EngineError> {
    if status == 200 {
        return Ok(());
    }
    if status == 403 || status == 429 {
        let retry_secs = retry_after.and_then(|s| s.trim().parse::<u64>().ok());
        return Err(EngineError::rate_limited(status, retry_secs));
    }
    Err(EngineError::new(
        ErrorCode::Network,
        format!("unexpected HTTP status {status}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_generation_is_ignored() {
        let mut feeds: HashMap<String, ProductFeed<u32>> = HashMap::new();
        feeds.insert(
            "un-agent-link".into(),
            ProductFeed {
                seq: 2,
                state: FeedState::Checking,
                offers: vec![],
                error: None,
            },
        );
        feeds.insert(
            "unvet".into(),
            ProductFeed {
                seq: 1,
                state: FeedState::Checking,
                offers: vec![],
                error: None,
            },
        );
        assert!(!apply_product_feed(&mut feeds, "un-agent-link", 1, Ok(vec![1])));
        assert_eq!(feeds["un-agent-link"].state, FeedState::Checking);
        assert!(apply_product_feed(&mut feeds, "un-agent-link", 2, Ok(vec![2])));
        assert_eq!(feeds["un-agent-link"].state, FeedState::Ready);
        assert_eq!(feeds["un-agent-link"].offers, vec![2]);
        assert_eq!(feeds["unvet"].state, FeedState::Checking);
    }

    #[test]
    fn http_status_parses_rate_limit() {
        assert!(check_http_status(200, None).is_ok());
        let err = check_http_status(429, Some("120")).unwrap_err();
        assert_eq!(err.code, ErrorCode::RateLimited);
        assert_eq!(err.retry_after_secs, Some(120));
        let err403 = check_http_status(403, None).unwrap_err();
        assert_eq!(err403.code, ErrorCode::RateLimited);
        assert_eq!(err403.retry_after_secs, None);
        let err500 = check_http_status(500, None).unwrap_err();
        assert_eq!(err500.code, ErrorCode::Network);
    }
}
