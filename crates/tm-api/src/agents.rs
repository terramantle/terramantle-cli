//! The agent endpoint, and the two org-wide answers it was built around.

use std::time::Duration;

use crate::error::ApiError;
use crate::generated::models::{OrgApplyPerformance, OrgExposure};
use crate::ops;
use crate::Client;

impl Client {
    /// `GET /api/v1/{org}/exposure` — what is vulnerable and where it runs.
    pub fn exposure(
        &self,
        org: &str,
        cve: Option<&str>,
        min_severity: Option<&str>,
        workspace: Option<&str>,
    ) -> Result<OrgExposure, ApiError> {
        let path = ops::GET_ORG_EXPOSURE.path(&[org])?;
        let mut query = Vec::new();
        for (k, v) in [
            ("cve", cve),
            ("min_severity", min_severity),
            ("workspace", workspace),
        ] {
            if let Some(v) = v {
                query.push((k, v.to_string()));
            }
        }
        self.http().get_json_query(&path, &query)
    }

    /// `GET /api/v1/{org}/apply-performance` — the slowest applies.
    pub fn apply_performance(
        &self,
        org: &str,
        days: u64,
        limit: u64,
    ) -> Result<OrgApplyPerformance, ApiError> {
        let path = ops::GET_ORG_APPLY_PERFORMANCE.path(&[org])?;
        self.http().get_json_query(
            &path,
            &[("days", days.to_string()), ("limit", limit.to_string())],
        )
    }

    /// `POST /mcp/{org}` — one JSON-RPC request, forwarded as it is. The status
    /// comes back with the body: a refusal has something to say.
    pub fn mcp(
        &self,
        org: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> Result<(u16, String), ApiError> {
        let path = ops::MCP.path(&[org])?;
        self.http()
            .post_text(&path, body, headers, Duration::from_secs(120))
    }
}
