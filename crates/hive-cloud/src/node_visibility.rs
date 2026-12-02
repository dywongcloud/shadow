//! Node visibility allowlist: the ONE predicate every tenant-facing node view and every
//! tenant-scheduling decision asks. A restricted node stays in registry.nodes() so gossip,
//! store-sync, replication, owner-chain election and quorum still see it.
//!
//! HIVE_NODE_VISIBLE_TO is a comma-separated operator-set list on EACH node:
//! tenant:<slug> (or a bare slug), user:<verified sub>, email:<verified address>,
//! or * for public. Unset/empty means public. A missing visible_to on the wire is a
//! pre-upgrade peer and means public; a present list fails CLOSED for anonymous,
//! untagged and unknown callers. Operators see all.

use std::sync::Arc;

use hive_edge::region::NodeInfo;

use crate::state::CloudState;

pub const ENV: &str = "HIVE_NODE_VISIBLE_TO";
const MAX_ENTRIES: usize = 64;
const MAX_ENTRY_BYTES: usize = 128;

#[derive(Clone, Debug, Default)]
pub struct Principal {
    pub tenant: Option<String>,
    pub subject: Option<String>,
    pub email: Option<String>,
    pub platform_admin: bool,
}

impl Principal {
    pub fn anonymous() -> Self {
        Self::default()
    }

    pub fn operator() -> Self {
        Self {
            platform_admin: true,
            ..Self::default()
        }
    }

    pub fn from_claims(claims: Option<&crate::auth::Claims>) -> Self {
        match claims {
            Some(c) => Self {
                tenant: Some(c.tenant.trim().to_string()),
                subject: Some(c.sub.trim().to_string()),
                email: (!c.email.trim().is_empty()).then(|| c.email.trim().to_ascii_lowercase()),
                platform_admin: c.platform_admin,
            },
            None => Self::anonymous(),
        }
    }

    /// Server-derived owner of a project: ProjectSettings.team, never a request header.
    pub fn from_team(team: &str) -> Self {
        let trimmed = team.trim();
        Self {
            tenant: (!trimmed.is_empty()).then(|| trimmed.to_string()),
            subject: None,
            email: None,
            platform_admin: false,
        }
    }

    /// Attach the verified human email carried by the deploy admission path. Empty or
    /// absent email stays absent, so a service, webhook or API-key principal cannot
    /// satisfy an email-only allowlist.
    pub fn with_email(mut self, email: Option<String>) -> Self {
        self.email = email
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty());
        self
    }
}

/// Canonicalize this process's operator-set allowlist for the mesh wire record. Never logs the
/// entries themselves. None means public; Some means restricted. A PRESENT but wholly invalid
/// value must fail CLOSED: returning None here would make a typo publish a hidden node to every
/// tenant, so it advertises an empty restricted list instead and logs a WARN.
pub fn advertised_from_env() -> Option<Vec<String>> {
    let raw = std::env::var(ENV).ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() || part.len() > MAX_ENTRY_BYTES || out.len() >= MAX_ENTRIES {
            continue;
        }
        let entry = if let Some(rest) = part
            .strip_prefix("tenant:")
            .or_else(|| part.strip_prefix("team:"))
        {
            let slug = crate::admin::norm(rest.trim());
            if slug.is_empty() {
                continue;
            }
            format!("tenant:{slug}")
        } else if let Some(sub) = part.strip_prefix("user:") {
            let sub = sub.trim();
            if sub.is_empty() {
                continue;
            }
            format!("user:{sub}")
        } else if let Some(addr) = part.strip_prefix("email:") {
            let addr = addr.trim().to_ascii_lowercase();
            if addr.is_empty() || !addr.contains('@') {
                continue;
            }
            format!("email:{addr}")
        } else if part == "*" {
            "*".to_string()
        } else if part.contains('@') {
            let addr = part.to_ascii_lowercase();
            format!("email:{addr}")
        } else {
            let slug = crate::admin::norm(part);
            if slug.is_empty() {
                continue;
            }
            slug.to_string()
        };
        if !out.iter().any(|e| e.eq_ignore_ascii_case(&entry)) {
            out.push(entry);
        }
    }
    if out.is_empty() {
        tracing::warn!(
            "HIVE_NODE_VISIBLE_TO is set but has no valid entries; node is restricted to no caller"
        );
        Some(out)
    } else {
        tracing::info!(entries = out.len(), "node visibility allowlist configured");
        Some(out)
    }
}

/// ONE predicate: does principal get to see or schedule onto node?
pub fn admits(node: &NodeInfo, principal: &Principal) -> bool {
    let Some(entries) = node.visible_to.as_ref() else {
        return true;
    };
    if entries.iter().any(|e| e == "*") {
        return true;
    }
    if principal.platform_admin {
        return true;
    }
    // Some([]) is a PRESENT, empty allowlist. It must deny, not publish: a
    // broken operator config or a truncated wire record is not consent to
    // make a hidden node public.
    if entries.is_empty() {
        return false;
    }
    let tenant = principal
        .tenant
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(crate::admin::norm)
        .unwrap_or("");
    if tenant.is_empty()
        || tenant == crate::admin::ANON_TENANT
        || tenant == crate::admin::UNTAGGED_TENANT
    {
        return false;
    }
    let subject = principal.subject.as_deref().unwrap_or("").trim();
    let email = principal.email.as_deref().unwrap_or("").trim();
    entries.iter().any(|entry| {
        if let Some(slug) = entry.strip_prefix("tenant:") {
            slug.eq_ignore_ascii_case(tenant)
        } else if let Some(sub) = entry.strip_prefix("user:") {
            !subject.is_empty() && sub == subject
        } else if let Some(addr) = entry.strip_prefix("email:") {
            !email.is_empty() && addr.eq_ignore_ascii_case(email)
        } else {
            entry.eq_ignore_ascii_case(tenant)
        }
    })
}

/// Filter a node-derived read for a tenant. registry.nodes() itself is NEVER filtered.
pub fn filter(nodes: Vec<NodeInfo>, principal: &Principal) -> Vec<NodeInfo> {
    nodes.into_iter().filter(|n| admits(n, principal)).collect()
}

/// Fail-closed lookup by node NAME for host-selection surfaces that hold only a name.
pub fn admits_node(c: &Arc<CloudState>, name: &str, principal: &Principal) -> bool {
    c.registry
        .nodes()
        .iter()
        .any(|n| n.name.eq_ignore_ascii_case(name) && admits(n, principal))
}
