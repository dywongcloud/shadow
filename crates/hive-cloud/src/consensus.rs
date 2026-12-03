//! Opt-in multi-writer quorum control plane.
//!
//! This is a Narwhal/Tusk-inspired subset: proposal DAG vertices carry causal parents,
//! each validator signs a short-lived vote, and a certificate commits only with 2f+1
//! distinct votes from a 3f+1 validator set. It is deliberately OPT-IN behind
//! HIVE_CP_MULTI_WRITER=1. With the flag off none of these code paths run and the
//! existing strict owner chain, may_act gate and wholesale store-sync adoption are
//! unchanged.
//!
//! Security bindings use HMAC-SHA256 over the fleet-shared HIVE_JWT_SECRET; content
//! identity uses BLAKE3. Transport identity is the already-verified iroh signer plus
//! HIVE_TRUSTED_NODE_IDS. Tenancy comes from the verified JWT claims, never a header.
//! No bearer token is persisted: each node re-mints a short-lived human token from
//! the MAC-bound claims when it applies a committed admin mutation.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use axum::body::{to_bytes, Body};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use blake3::hash as blake3_hash;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use tokio::sync::Notify;
use tokio::time::{Duration, Instant};
use tower::ServiceExt;

use crate::auth::{self, Claims};
use crate::leadership::Job;
use crate::state::CloudState;

const ENV_ENABLED: &str = "HIVE_CP_MULTI_WRITER";
const ENV_VALIDATORS: &str = "HIVE_CONSENSUS_VALIDATORS";
const MIN_VALIDATORS: usize = 4;
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const PROPOSAL_TTL_MS: u64 = 300_000;
const HUMAN_TOKEN_TTL_SECS: i64 = 90;
const FUTURE_SKEW_MS: u64 = 5 * 60 * 1000;
const MAX_KEY_BYTES: usize = 256;
const MAX_VALUE_BYTES: usize = 64 * 1024;

static LOG: OnceLock<Mutex<ConsensusLog>> = OnceLock::new();
static ADMIN: OnceLock<Mutex<Option<Router>>> = OnceLock::new();
static NOTIFY: OnceLock<Notify> = OnceLock::new();
static APPLY_SCANS: AtomicU64 = AtomicU64::new(0);
static APPLY_SCANNED: AtomicU64 = AtomicU64::new(0);
static APPLY_VISITED: AtomicU64 = AtomicU64::new(0);
static APPLY_COMMITTED: AtomicU64 = AtomicU64::new(0);

fn notify() -> &'static Notify {
    NOTIFY.get_or_init(Notify::new)
}

fn lock_log() -> MutexGuard<'static, ConsensusLog> {
    LOG.get_or_init(|| Mutex::new(ConsensusLog::default()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

fn env_list(key: &str) -> Vec<String> {
    std::env::var(key)
        .ok()
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn enabled() -> bool {
    std::env::var(ENV_ENABLED)
        .ok()
        .map(|v| v.trim() == "1")
        .unwrap_or(false)
}

pub fn validators() -> Vec<String> {
    let mut v = env_list(ENV_VALIDATORS);
    if v.is_empty() {
        v = env_list("HIVE_CP_OWNER_CHAIN");
    }
    v.sort();
    v.dedup();
    v
}

pub fn quorum() -> Option<usize> {
    let n = validators().len();
    if n < MIN_VALIDATORS {
        return None;
    }
    let f = (n - 1) / 3;
    Some(2 * f + 1)
}

fn jwt_secret() -> Option<String> {
    std::env::var("HIVE_JWT_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn jwt_configured() -> bool {
    jwt_secret().is_some()
}

fn binding_key() -> Vec<u8> {
    jwt_secret().unwrap_or_default().into_bytes()
}

fn mac_hex(key: &[u8], msg: &[u8]) -> Result<String, String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|e| e.to_string())?;
    mac.update(msg);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn ct_eq(a: &str, b: &str) -> bool {
    ring::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

fn claims_bytes(c: &HumanClaims) -> Result<Vec<u8>, String> {
    serde_json::to_vec(c).map_err(|e| e.to_string())
}

fn claims_mac(c: &HumanClaims) -> Result<String, String> {
    mac_hex(&binding_key(), &claims_bytes(c)?)
}

fn proposal_digest(p: &Proposal) -> Result<String, String> {
    let core = json!({
        "round": p.round,
        "epoch": p.epoch,
        "writer": p.writer,
        "claims": p.claims,
        "claims_mac": p.claims_mac,
        "method": p.method,
        "path": p.path,
        "body": p.body,
        "parents": p.parents,
        "created_ms": p.created_ms,
    });
    let bytes = serde_json::to_vec(&core).map_err(|e| e.to_string())?;
    Ok(blake3_hash(&bytes).to_hex().as_str().to_string())
}

fn vote_mac(digest: &str, voter: &str, token: &str, signer: Option<&str>) -> Result<String, String> {
    let msg = format!("{}|{}|{}|{}", digest, voter, token, signer.unwrap_or(""));
    mac_hex(&binding_key(), msg.as_bytes())
}

fn round_deadline_ms() -> u64 {
    std::env::var("HIVE_GOSSIP_ROUND_DEADLINE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(4000)
        .clamp(500, 30_000)
}

fn leash_ms() -> u64 {
    std::env::var("HIVE_GOSSIP_STRAGGLER_LEASH_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(1500)
        .clamp(100, 10_000)
}

pub fn eligible_mutation(path: &str) -> bool {
    let p = path.split('?').next().unwrap_or(path);
    let parts: Vec<&str> = p.trim_matches('/').split('/').collect();
    let project_env = parts.len() >= 4
        && parts[0] == "v1"
        && parts[1] == "projects"
        && parts[3] == "env";
    let team_settings = parts.len() >= 4
        && parts[0] == "v1"
        && parts[1] == "teams"
        && parts[3] == "settings";
    project_env || team_settings
}

fn is_kv_path(path: &str) -> bool {
    path.split('?').next().unwrap_or(path).starts_with("/v1/consensus/v1/kv/")
}

pub fn may_act(cloud: &CloudState, _job: Job) -> bool {
    if !enabled() {
        return false;
    }
    let Some(q) = quorum() else {
        return false;
    };
    let vals = validators();
    if !vals.contains(&cloud.node_name) {
        return false;
    }
    if cloud.mesh_health().isolated {
        return false;
    }
    if !cloud.expected_peer_ids.is_empty() && cloud.last_gossip_ms() == 0 {
        return false;
    }
    let contact = cloud.direct_contact_ids();
    let nodes = cloud.registry.nodes();
    let reached = vals
        .iter()
        .filter(|v| {
            if **v == cloud.node_name {
                return true;
            }
            let endpoint = nodes
                .iter()
                .find(|n| &n.name == *v)
                .and_then(|n| n.peer_id.clone())
                .or_else(|| cloud.registry.peer_identity(v).and_then(|i| i.endpoint_id))
                .and_then(|s| s.parse::<iroh::EndpointId>().ok());
            match endpoint {
                Some(id) => {
                    contact.contains(&id)
                        && hive_p2p::peer_trusted(&cloud.trusted_peer_ids, &id.to_string())
                }
                None => false,
            }
        })
        .count();
    reached >= q
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HumanClaims {
    pub sub: String,
    pub tenant: String,
    pub role: String,
    pub platform_admin: bool,
    pub email: String,
    pub otp_at: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Proposal {
    pub digest: String,
    pub round: u64,
    pub epoch: u64,
    pub writer: String,
    pub claims: HumanClaims,
    pub claims_mac: String,
    pub method: String,
    pub path: String,
    pub body: Value,
    pub parents: Vec<String>,
    pub created_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Vote {
    pub digest: String,
    pub voter: String,
    pub token: String,
    pub signer: Option<String>,
    pub mac: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Certificate {
    pub digest: String,
    pub round: u64,
    pub writer: String,
    pub proposal: Proposal,
    pub votes: Vec<Vote>,
    pub committed_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsensusValue {
    pub value: String,
    pub writer: String,
    pub digest: String,
    pub updated_ms: u64,
    pub tombstone: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SyncedConsensus {
    pub round: u64,
    pub parents: Vec<String>,
    pub proposals: BTreeMap<String, Proposal>,
    pub certificates: BTreeMap<String, Certificate>,
    pub applied: BTreeSet<String>,
    pub failed: BTreeSet<String>,
    pub kv: BTreeMap<String, ConsensusValue>,
    pub updated_ms: BTreeMap<String, u64>,
    pub tombstones: BTreeMap<String, u64>,
    /// Node-local bounded applier queue. Never crosses store-sync and never
    /// becomes a source of adopted log metadata.
    #[serde(skip)]
    pub pending: VecDeque<String>,
    #[serde(skip)]
    pub pending_set: BTreeSet<String>,
}

/// Only verified per-row KV state crosses store-sync. Proposals, certificates,
/// applied marks, round and parents are local commit-log state and are NEVER
/// adopted from a peer snapshot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SyncedKv {
    pub kv: BTreeMap<String, ConsensusValue>,
    pub updated_ms: BTreeMap<String, u64>,
    pub tombstones: BTreeMap<String, u64>,
}

#[derive(Default)]
struct ConsensusLog {
    inner: SyncedConsensus,
}

fn synced_kv() -> SyncedKv {
    let l = lock_log();
    SyncedKv {
        kv: l.inner.kv.clone(),
        updated_ms: l.inner.updated_ms.clone(),
        tombstones: l.inner.tombstones.clone(),
    }
}

fn future_ok(ts: u64, now: u64) -> bool {
    ts > 0 && ts <= now.saturating_add(FUTURE_SKEW_MS)
}

fn valid_key(k: &str) -> bool {
    !k.trim().is_empty()
        && k.len() <= MAX_KEY_BYTES
        && !k.chars().any(|c| c.is_control())
        && !k.contains('/')
        && !k.contains('\\')
}

fn valid_value(v: &ConsensusValue, vals: &[String], now: u64) -> bool {
    let digest_ok = v.digest.len() == 64
        && v.digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && hex::decode(&v.digest)
            .map(|b| b.len() == 32)
            .unwrap_or(false);
    future_ok(v.updated_ms, now)
        && digest_ok
        && vals.contains(&v.writer)
        && v.value.len() <= MAX_VALUE_BYTES
        && (!v.tombstone || v.value.is_empty())
}

fn row_rank(v: &ConsensusValue) -> Result<String, String> {
    let bytes = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    Ok(blake3_hash(&bytes).to_hex().as_str().to_string())
}

pub fn snapshot_bytes() -> Vec<u8> {
    serde_json::to_vec(&synced_kv()).unwrap_or_default()
}

pub fn adopt_snapshot(bytes: &[u8]) -> Option<usize> {
    let incoming: SyncedKv = serde_json::from_slice(bytes).ok()?;
    let now = hive_core::now_ms();
    let vals = validators();
    let mut l = lock_log();
    let s = &mut l.inner;
    let mut n = 0usize;
    for (k, v) in incoming.kv {
        if !valid_key(&k) || !valid_value(&v, &vals, now) {
            continue;
        }
        if incoming.updated_ms.get(&k).copied().unwrap_or(0) != v.updated_ms {
            continue;
        }
        let incoming_tomb = incoming.tombstones.get(&k).copied().unwrap_or(0);
        if incoming_tomb > v.updated_ms {
            continue;
        }
        let local_tomb = s.tombstones.get(&k).copied().unwrap_or(0);
        if local_tomb >= v.updated_ms {
            continue;
        }
        let local_ts = s.updated_ms.get(&k).copied().unwrap_or(0);
        let local_rank = s
            .kv
            .get(&k)
            .and_then(|x| row_rank(x).ok())
            .unwrap_or_default();
        let incoming_rank = match row_rank(&v) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let wins = v.updated_ms > local_ts
            || (v.updated_ms == local_ts && incoming_rank > local_rank);
        if !wins {
            continue;
        }
        if v.tombstone {
            s.kv.remove(&k);
            s.updated_ms.insert(k.clone(), v.updated_ms);
            s.tombstones.insert(k.clone(), v.updated_ms);
        } else {
            let ts = v.updated_ms;
            s.kv.insert(k.clone(), v);
            s.updated_ms.insert(k.clone(), ts);
        }
        n += 1;
    }
    for (k, ts) in incoming.tombstones {
        if !valid_key(&k) || !future_ok(ts, now) {
            continue;
        }
        let cur = s.tombstones.get(&k).copied().unwrap_or(0);
        if ts <= cur {
            continue;
        }
        let row_ts = s.updated_ms.get(&k).copied().unwrap_or(0);
        if ts >= row_ts {
            s.kv.remove(&k);
            s.updated_ms.insert(k.clone(), ts);
            s.tombstones.insert(k.clone(), ts);
            n += 1;
        }
    }
    notify().notify_waiters();
    Some(n)
}

fn local_signer(cloud: &CloudState) -> Option<String> {
    cloud
        .registry
        .nodes()
        .into_iter()
        .find(|n| n.is_self)
        .and_then(|n| n.peer_id)
        .filter(|s| !s.is_empty())
}

fn validator_transports(cloud: &CloudState) -> Vec<(String, String, String)> {
    let vals = validators();
    cloud
        .registry
        .nodes()
        .into_iter()
        .filter_map(|n| {
            if !vals.contains(&n.name) || n.name == cloud.node_name {
                return None;
            }
            let id = n.peer_id.filter(|s| !s.is_empty())?;
            let addr = n.iroh_addr.filter(|s| !s.is_empty())?;
            Some((n.name, id, addr))
        })
        .collect()
}

fn signer_validator(cloud: &CloudState, signer: Option<&str>) -> Result<String, String> {
    let s = signer.ok_or_else(|| "missing verified iroh signer".to_string())?;
    if !hive_p2p::peer_trusted(&cloud.trusted_peer_ids, s) {
        return Err("consensus signer is not in HIVE_TRUSTED_NODE_IDS".into());
    }
    let name = cloud
        .registry
        .nodes()
        .into_iter()
        .find(|n| n.peer_id.as_deref() == Some(s))
        .map(|n| n.name)
        .ok_or_else(|| "consensus signer has no registry name".to_string())?;
    if !validators().contains(&name) {
        return Err("consensus signer is not a validator".into());
    }
    Ok(name)
}

fn vote_signer_ok(cloud: &CloudState, signer: Option<&str>, voter: &str) -> bool {
    let Some(s) = signer.filter(|s| !s.is_empty()) else {
        return !jwt_configured() && voter == cloud.node_name;
    };
    if !hive_p2p::peer_trusted(&cloud.trusted_peer_ids, s) {
        return false;
    }
    cloud
        .registry
        .nodes()
        .into_iter()
        .any(|n| n.name == voter && n.peer_id.as_deref() == Some(s))
}

fn mesh_token() -> Option<String> {
    if !jwt_configured() {
        return None;
    }
    auth::issue_with_email("mesh-internal", "mesh", "service", false, 90, "").ok()
}

fn mesh_claims(token: Option<&str>) -> Result<Claims, String> {
    if let Some(tok) = token.filter(|t| !t.is_empty()) {
        let c = auth::verify(tok).map_err(|_| "invalid mesh delegation token".to_string())?;
        if !auth::is_mesh_internal(&c) || c.tenant != "mesh" || c.platform_admin {
            return Err("mesh delegation is not a fleet service token for tenant mesh".into());
        }
        return Ok(c);
    }
    if jwt_configured() {
        return Err("missing mesh delegation token".into());
    }
    Ok(Claims {
        sub: "mesh-internal".into(),
        tenant: "mesh".into(),
        role: "service".into(),
        iat: 0,
        exp: 0,
        platform_admin: false,
        email: String::new(),
    })
}

fn mesh_authority(
    cloud: &CloudState,
    signer: Option<&str>,
    token: Option<&str>,
) -> Result<(Claims, String), String> {
    let claims = mesh_claims(token)?;
    let mut headers = HeaderMap::new();
    if let Some(tok) = token.filter(|t| !t.is_empty()) {
        if let Ok(v) = HeaderValue::from_str(&format!("Bearer {tok}")) {
            headers.insert(header::AUTHORIZATION, v);
        }
    }
    crate::admin::require_mesh_rpc(&headers, Some(&claims), Some("mesh"))
        .map_err(|(_, msg)| msg)?;
    let signer_name = signer_validator(cloud, signer)?;
    Ok((claims, signer_name))
}

fn verify_proposal(
    cloud: &CloudState,
    p: &Proposal,
    signer_name: &str,
) -> Result<(), String> {
    if p.writer != signer_name || !validators().contains(&p.writer) {
        return Err("proposal writer does not match the verified signer".into());
    }
    if p.epoch < cloud.cluster.epoch() {
        return Err("proposal carries a stale control-plane epoch".into());
    }
    if p.created_ms == 0 || hive_core::now_ms().saturating_sub(p.created_ms) > PROPOSAL_TTL_MS {
        return Err("proposal is expired".into());
    }
    let t = p.claims.tenant.trim();
    if t.is_empty()
        || t == crate::admin::ANON_TENANT
        || t == crate::admin::UNTAGGED_TENANT
    {
        return Err("proposal tenant is empty, anonymous or untagged".into());
    }
    let d = proposal_digest(p)?;
    if !ct_eq(&d, &p.digest) {
        return Err("proposal digest mismatch".into());
    }
    let cm = claims_mac(&p.claims)?;
    if !ct_eq(&cm, &p.claims_mac) {
        return Err("proposal claims MAC mismatch".into());
    }
    // Parent hashes are bounded causal hints, not a local-state precondition.
    // A restarted validator has an empty commit log; requiring every parent to
    // already exist locally would wedge the whole quorum forever. Safety stays
    // in the verified signer, epoch/TTL, claims MAC, proposal digest, distinct
    // quorum votes and deterministic KV convergence.
    let q = quorum().unwrap_or(1);
    if p.parents.len() > q {
        return Err("proposal carries too many parent hints".into());
    }
    let mut seen = HashSet::new();
    let mut previous: Option<&str> = None;
    for parent in &p.parents {
        if parent.len() != 64
            || !parent
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err("proposal parent hint is not a lowercase BLAKE3 digest".into());
        }
        if !seen.insert(parent.as_str()) {
            return Err("proposal parent hints are not unique".into());
        }
        if previous.is_some_and(|prev| prev >= parent.as_str()) {
            return Err("proposal parent hints are not sorted".into());
        }
        previous = Some(parent.as_str());
    }
    Ok(())
}

fn verify_vote(cloud: &CloudState, v: &Vote, p: &Proposal) -> Result<(), String> {
    if v.digest != p.digest {
        return Err("vote digest mismatch".into());
    }
    if !validators().contains(&v.voter) {
        return Err("vote is not from a configured validator".into());
    }
    if !vote_signer_ok(cloud, v.signer.as_deref(), &v.voter) {
        return Err("vote signer does not bind to its voter".into());
    }
    let expected = vote_mac(&p.digest, &v.voter, &v.token, v.signer.as_deref())?;
    if !ct_eq(&expected, &v.mac) {
        return Err("vote MAC mismatch".into());
    }
    if v.token.is_empty() {
        if jwt_configured() {
            return Err("vote is missing its signed mesh token".into());
        }
    } else {
        let c = auth::verify(&v.token).map_err(|_| "invalid vote token".to_string())?;
        if !auth::is_mesh_internal(&c) || c.tenant != "mesh" || c.platform_admin {
            return Err("vote token is not a fleet mesh delegation".into());
        }
    }
    Ok(())
}

fn verify_certificate(
    cloud: &CloudState,
    cert: &Certificate,
    signer_name: &str,
) -> Result<(), String> {
    if cert.writer != signer_name || cert.proposal.writer != signer_name {
        return Err("certificate writer does not match the verified signer".into());
    }
    if cert.digest != cert.proposal.digest {
        return Err("certificate digest mismatch".into());
    }
    if cert.round != cert.proposal.round {
        return Err("certificate round is not bound to the signed proposal".into());
    }
    verify_proposal(cloud, &cert.proposal, signer_name)?;
    let q = quorum().ok_or_else(|| "validator set is too small for BFT quorum".to_string())?;
    if cert.votes.len() < q {
        return Err("certificate has fewer votes than the quorum".into());
    }
    let mut seen = HashSet::new();
    for v in &cert.votes {
        verify_vote(cloud, v, &cert.proposal)?;
        seen.insert(v.voter.clone());
    }
    if seen.len() < q {
        return Err("certificate has fewer distinct voters than the quorum".into());
    }
    Ok(())
}

fn issue_vote(cloud: &CloudState, p: &Proposal) -> Result<Vote, String> {
    let token = mesh_token().unwrap_or_default();
    let signer = local_signer(cloud);
    let mac = vote_mac(&p.digest, &cloud.node_name, &token, signer.as_deref())?;
    Ok(Vote {
        digest: p.digest.clone(),
        voter: cloud.node_name.clone(),
        token,
        signer,
        mac,
    })
}

fn merge_certificate(cert: Certificate) -> Result<(), String> {
    let q = quorum().unwrap_or(1);
    let mut l = lock_log();
    let s = &mut l.inner;
    s.proposals.insert(cert.digest.clone(), cert.proposal.clone());
    s.certificates.insert(cert.digest.clone(), cert.clone());
    s.round = s.round.max(cert.round);
    let mut parents: Vec<String> = s.certificates.keys().rev().take(q).cloned().collect();
    parents.sort();
    s.parents = parents;
    if !s.applied.contains(&cert.digest)
        && !s.failed.contains(&cert.digest)
        && s.pending_set.insert(cert.digest.clone())
    {
        s.pending.push_back(cert.digest.clone());
    }
    drop(l);
    notify().notify_one();
    Ok(())
}

fn human_claims(c: &Claims, otp_at: Option<u64>) -> HumanClaims {
    HumanClaims {
        sub: c.sub.clone(),
        tenant: c.tenant.clone(),
        role: c.role.clone(),
        platform_admin: c.platform_admin,
        email: c.email.clone(),
        otp_at,
    }
}

fn mint_human_token(c: &HumanClaims) -> Result<String, String> {
    if let Some(at) = c.otp_at {
        auth::issue_otp_satisfied_with_email(
            &c.sub,
            &c.tenant,
            &c.role,
            c.platform_admin,
            HUMAN_TOKEN_TTL_SECS,
            at,
            &c.email,
        )
        .map_err(|e| e.to_string())
    } else {
        auth::issue_with_email(
            &c.sub,
            &c.tenant,
            &c.role,
            c.platform_admin,
            HUMAN_TOKEN_TTL_SECS,
            &c.email,
        )
        .map_err(|e| e.to_string())
    }
}

fn set_admin_router(router: Router) {
    let lock = ADMIN.get_or_init(|| Mutex::new(None));
    match lock.lock() {
        Ok(mut g) => *g = Some(router),
        Err(p) => *p.into_inner() = Some(router),
    }
}

fn admin_router() -> Result<Router, String> {
    let lock = ADMIN.get_or_init(|| Mutex::new(None));
    let g = lock.lock().unwrap_or_else(|p| p.into_inner());
    g.clone()
        .ok_or_else(|| "consensus admin router is not installed".to_string())
}

async fn apply_admin(p: &Proposal, _c: &Certificate) -> Result<Response, String> {
    let token = mint_human_token(&p.claims)?;
    let method = Method::from_bytes(p.method.as_bytes()).map_err(|e| e.to_string())?;
    let uri: Uri = p.path.parse::<Uri>().map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(&p.body).map_err(|e| e.to_string())?;
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::from(body))
        .map_err(|e| e.to_string())?;
    {
        let h = req.headers_mut();
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|e| e.to_string())?,
        );
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(
            HeaderName::from_static("x-hive-consensus-applied"),
            HeaderValue::from_static("1"),
        );
        if let Ok(internal) = std::env::var("HIVE_INTERNAL_TOKEN") {
            if let Ok(v) = HeaderValue::from_str(&internal) {
                h.insert(HeaderName::from_static("x-hive-internal"), v);
            }
        }
    }
    let router = admin_router()?;
    match router.oneshot(req).await {
        Ok(resp) => Ok(resp),
        Err(_) => Err("admin router refused a committed proposal".into()),
    }
}

fn apply_kv(p: &Proposal, c: &Certificate) -> Result<Response, String> {
    let key = p
        .path
        .trim_start_matches("/v1/consensus/v1/kv/")
        .split('?')
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    if !valid_key(&key) {
        return Err("consensus key path is invalid".into());
    }
    let tombstone = p.method.eq_ignore_ascii_case("DELETE");
    let value = if tombstone {
        String::new()
    } else {
        p.body
            .get("value")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "consensus write needs a string value".to_string())?
            .to_string()
    };
    if value.len() > MAX_VALUE_BYTES {
        return Err("consensus value too large".into());
    }
    // The row timestamp comes from proposal.created_ms, which is inside the
    // proposal digest bound by every signed vote. Certificate.committed_ms is
    // writer-controlled and unsigned, so it must never choose a row winner.
    let stamp = p.created_ms;
    let candidate = ConsensusValue {
        value,
        writer: p.writer.clone(),
        digest: p.digest.clone(),
        updated_ms: stamp,
        tombstone,
    };
    let candidate_rank = row_rank(&candidate)?;
    let mut l = lock_log();
    let cur = l.inner.updated_ms.get(&key).copied().unwrap_or(0);
    let tomb_ts = l.inner.tombstones.get(&key).copied().unwrap_or(0);
    if stamp < cur || stamp <= tomb_ts {
        return Ok(Json(json!({"ok": true, "stale": true, "key": key})).into_response());
    }
    if stamp == cur {
        let local_rank = l
            .inner
            .kv
            .get(&key)
            .and_then(|v| row_rank(v).ok())
            .unwrap_or_default();
        if candidate_rank <= local_rank {
            return Ok(Json(json!({"ok": true, "stale": true, "key": key})).into_response());
        }
    }
    if tombstone {
        l.inner.kv.remove(&key);
        l.inner.updated_ms.insert(key.clone(), stamp);
        l.inner.tombstones.insert(key.clone(), stamp);
    } else {
        l.inner.kv.insert(key.clone(), candidate);
        l.inner.updated_ms.insert(key.clone(), stamp);
    }
    Ok(
        Json(json!({"ok": true, "key": key, "digest": p.digest, "quorum": c.votes.len()}))
            .into_response(),
    )
}

async fn apply_one(
    cloud: &Arc<CloudState>,
    p: &Proposal,
    c: &Certificate,
) -> Response {
    {
        let l = lock_log();
        if l.inner.applied.contains(&p.digest) {
            return Json(json!({"ok": true, "already": true, "digest": p.digest})).into_response();
        }
        if l.inner.failed.contains(&p.digest) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "consensus committed mutation could not be applied",
            )
                .into_response();
        }
    }
    let result = if is_kv_path(&p.path) {
        apply_kv(p, c)
    } else {
        apply_admin(p, c).await
    };
    match result {
        Ok(resp) => {
            {
                let mut l = lock_log();
                l.inner.applied.insert(p.digest.clone());
                l.inner.failed.remove(&p.digest);
            }
            if !resp.status().is_success() {
                tracing::warn!(
                    node = %cloud.node_name,
                    digest = %p.digest,
                    status = %resp.status(),
                    "consensus committed mutation applied with a non-success response"
                );
            }
            resp
        }
        Err(msg) => {
            {
                let mut l = lock_log();
                l.inner.failed.insert(p.digest.clone());
            }
            tracing::warn!(node = %cloud.node_name, digest = %p.digest, error = %msg, "consensus committed mutation could not be applied");
            (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response()
        }
    }
}

async fn apply_pending(cloud: &Arc<CloudState>) {
    APPLY_SCANS.fetch_add(1, Ordering::Relaxed);
    let digests: Vec<String> = {
        let mut l = lock_log();
        l.inner.pending.drain(..).collect()
    };
    let mut pending: Vec<(Proposal, Certificate)> = {
        let mut l = lock_log();
        digests
            .into_iter()
            .filter_map(|digest| {
                l.inner.pending_set.remove(&digest);
                if l.inner.applied.contains(&digest) || l.inner.failed.contains(&digest) {
                    return None;
                }
                let cert = l.inner.certificates.get(&digest)?.clone();
                let proposal = l.inner.proposals.get(&digest)?.clone();
                Some((proposal, cert))
            })
            .collect()
    };
    APPLY_SCANNED.fetch_add(pending.len() as u64, Ordering::Relaxed);
    APPLY_VISITED.fetch_add(pending.len() as u64, Ordering::Relaxed);
    pending.sort_by(|a, b| {
        a.1.round
            .cmp(&b.1.round)
            .then_with(|| a.0.digest.cmp(&b.0.digest))
    });
    for (p, c) in pending {
        let _ = apply_one(cloud, &p, &c).await;
        APPLY_COMMITTED.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn spawn_applier(cloud: Arc<CloudState>) {
    crate::bulkhead::spawn(async move {
        loop {
            apply_pending(&cloud).await;
            let _ = tokio::time::timeout(Duration::from_millis(500), notify().notified()).await;
        }
    });
}

async fn broadcast_commit(
    cloud: &Arc<CloudState>,
    targets: &[(String, String, String)],
    cert: &Certificate,
    qs: &str,
) {
    let body = Arc::new(serde_json::to_vec(cert).unwrap_or_default());
    for (name, id, addr) in targets {
        let cloud = cloud.clone();
        let name = name.clone();
        let id = id.clone();
        let addr = addr.clone();
        let body = body.clone();
        let qs = qs.to_string();
        crate::bulkhead::spawn(async move {
            let path = format!("/v1/consensus/v1/commit?{qs}&name={name}");
            let _ = crate::gossip::request_to(
                &cloud,
                &id,
                &addr,
                hive_p2p::GOSSIP_POST,
                &path,
                body.as_slice(),
                4,
            )
            .await;
        });
    }
}

pub async fn submit(
    cloud: &Arc<CloudState>,
    req: Request<Body>,
    claims: Claims,
    otp_at: Option<u64>,
) -> Response {
    if !enabled() {
        return (StatusCode::SERVICE_UNAVAILABLE, "multi-writer consensus is disabled").into_response();
    }
    let q = match quorum() {
        Some(q) => q,
        None => {
            return (StatusCode::SERVICE_UNAVAILABLE, "validator set is too small for quorum")
                .into_response()
        }
    };
    if !validators().contains(&cloud.node_name) {
        return (StatusCode::SERVICE_UNAVAILABLE, "this node is not a consensus validator")
            .into_response();
    }
    if !may_act(cloud, Job::IncidentReconcile) {
        return (StatusCode::SERVICE_UNAVAILABLE, "consensus quorum is unavailable; HOLD")
            .into_response();
    }
    if req.headers().contains_key("x-hive-consensus-applied") {
        return (StatusCode::BAD_REQUEST, "consensus proposal loop detected").into_response();
    }
    let t = claims.tenant.trim();
    if t.is_empty()
        || t == crate::admin::ANON_TENANT
        || t == crate::admin::UNTAGGED_TENANT
    {
        return (StatusCode::FORBIDDEN, "verified tenant is required").into_response();
    }
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    if !is_kv_path(&path) && !eligible_mutation(&path) {
        return (StatusCode::BAD_REQUEST, "mutation is not eligible for consensus yet")
            .into_response();
    }
    let method = req.method().as_str().to_string();
    let (_parts, body) = req.into_parts();
    let body_bytes = match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => {
            return (StatusCode::PAYLOAD_TOO_LARGE, "consensus proposal body too large")
                .into_response()
        }
    };
    let body_json: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    let (round, parents) = {
        let l = lock_log();
        (l.inner.round, l.inner.parents.clone())
    };
    let hc = human_claims(&claims, otp_at);
    let cm = match claims_mac(&hc) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let mut proposal = Proposal {
        digest: String::new(),
        round,
        epoch: cloud.cluster.epoch(),
        writer: cloud.node_name.clone(),
        claims: hc,
        claims_mac: cm,
        method,
        path,
        body: body_json,
        parents,
        created_ms: hive_core::now_ms(),
    };
    proposal.digest = match proposal_digest(&proposal) {
        Ok(d) => d,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    if let Err(e) = verify_proposal(cloud, &proposal, &cloud.node_name) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    {
        let mut l = lock_log();
        l.inner.proposals.insert(proposal.digest.clone(), proposal.clone());
    }
    let qs = crate::admin::mesh_team_qs("mesh");
    let mut br = crate::bounded_round::BoundedRound::<Option<Vote>>::new();
    let _ = br.begin();
    let current_round = br.round();
    let proposal_bytes = serde_json::to_vec(&proposal).unwrap_or_default();
    let targets = validator_transports(cloud);
    for (name, id, addr) in &targets {
        let cloud = cloud.clone();
        let name = name.clone();
        let id = id.clone();
        let addr = addr.clone();
        let qs = qs.clone();
        let body = proposal_bytes.clone();
        let task_name = name.clone();
        br.spawn(&task_name, async move {
            let path = format!("/v1/consensus/v1/propose?{qs}&name={name}");
            match crate::gossip::request_to(
                &cloud,
                &id,
                &addr,
                hive_p2p::GOSSIP_POST,
                &path,
                &body,
                8,
            )
            .await
            {
                Some(b) => serde_json::from_slice::<Value>(&b)
                    .ok()
                    .and_then(|v| v.get("vote").cloned())
                    .and_then(|v| serde_json::from_value::<Vote>(v).ok()),
                None => None,
            }
        });
    }
    let deadline = Instant::now() + Duration::from_millis(round_deadline_ms());
    let (landed, _outstanding) = br.collect_leashed(deadline, |_| Some(leash_ms())).await;
    let mut votes = Vec::new();
    match issue_vote(cloud, &proposal) {
        Ok(v) => match verify_vote(cloud, &v, &proposal) {
            Ok(()) => votes.push(v),
            Err(e) => tracing::warn!(error = %e, "local consensus vote failed verification"),
        },
        Err(e) => tracing::warn!(error = %e, "local consensus vote could not be issued"),
    }
    for (r, _key, vote) in landed {
        if r != current_round {
            continue;
        }
        if let Some(v) = vote {
            match verify_vote(cloud, &v, &proposal) {
                Ok(()) => votes.push(v),
                Err(e) => tracing::warn!(error = %e, "remote consensus vote failed verification"),
            }
        }
    }
    let mut seen = HashSet::new();
    votes.retain(|v| seen.insert(v.voter.clone()));
    if votes.len() < q {
        tracing::warn!(
            votes = votes.len(),
            quorum = q,
            "consensus proposal did not reach quorum; HOLD"
        );
        return (StatusCode::SERVICE_UNAVAILABLE, "consensus quorum is unavailable; HOLD")
            .into_response();
    }
    votes.sort_by(|a, b| a.voter.cmp(&b.voter));
    let cert = Certificate {
        digest: proposal.digest.clone(),
        round: proposal.round,
        writer: cloud.node_name.clone(),
        proposal: proposal.clone(),
        votes,
        committed_ms: hive_core::now_ms(),
    };
    if let Err(e) = merge_certificate(cert.clone()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    broadcast_commit(cloud, &targets, &cert, &qs).await;
    apply_one(cloud, &proposal, &cert).await
}

fn query_param(path: &str, key: &str) -> Option<String> {
    let q = path.split_once('?')?.1;
    let prefix = format!("{key}=");
    q.split('&').find_map(|part| {
        part.strip_prefix(&prefix)
            .map(|v| v.to_string())
            .filter(|v| !v.is_empty())
    })
}

pub async fn mesh_dispatch(
    cloud: &Arc<CloudState>,
    operation: &str,
    signer: Option<&str>,
    token: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let result: Result<Value, String> = async {
        let (_claims, signer_name) = mesh_authority(cloud, signer, token)?;
        match operation {
            "propose" => {
                let p: Proposal =
                    serde_json::from_slice(body).map_err(|e| format!("malformed proposal: {e}"))?;
                verify_proposal(cloud, &p, &signer_name)?;
                {
                    let mut l = lock_log();
                    l.inner.proposals.insert(p.digest.clone(), p.clone());
                }
                let vote = issue_vote(cloud, &p)?;
                verify_vote(cloud, &vote, &p)?;
                Ok(json!({"vote": vote}))
            }
            "commit" => {
                let cert: Certificate =
                    serde_json::from_slice(body).map_err(|e| format!("malformed certificate: {e}"))?;
                verify_certificate(cloud, &cert, &signer_name)?;
                merge_certificate(cert)?;
                Ok(json!({"ok": true}))
            }
            "query" => Ok(serde_json::to_value(synced_kv()).unwrap_or_else(|_| json!({}))),
            _ => Err("unknown consensus operation".into()),
        }
    }
    .await;
    let value = match result {
        Ok(v) => v,
        Err(e) => json!({"error": e}),
    };
    serde_json::to_vec(&value).unwrap_or_default()
}

async fn http_kv_put(
    State(cloud): State<Arc<CloudState>>,
    Path(_key): Path<String>,
    claims: Option<Extension<Claims>>,
    req: Request<Body>,
) -> Response {
    let Some(Extension(c)) = claims else {
        return (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response();
    };
    let token = auth::extract_token(req.headers());
    let otp_at = auth::step_up_claim(&c, token.as_deref());
    submit(&cloud, req, c, otp_at).await
}

fn operator_or_fleet(c: &Claims) -> bool {
    c.platform_admin || auth::is_fleet_service(c)
}

async fn http_kv_get(
    State(_cloud): State<Arc<CloudState>>,
    Path(key): Path<String>,
    claims: Option<Extension<Claims>>,
) -> Response {
    let Some(Extension(c)) = claims else {
        return (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response();
    };
    if !operator_or_fleet(&c) {
        return (StatusCode::FORBIDDEN, "operator or fleet authority required").into_response();
    }
    let l = lock_log();
    if l.inner.tombstones.contains_key(&key) {
        return (StatusCode::NOT_FOUND, "consensus key not found").into_response();
    }
    match l.inner.kv.get(&key) {
        Some(v) if !v.tombstone => Json(json!({
            "key": key,
            "value": v.value,
            "writer": v.writer,
            "digest": v.digest,
            "updated_ms": v.updated_ms
        }))
        .into_response(),
        _ => (StatusCode::NOT_FOUND, "consensus key not found").into_response(),
    }
}

async fn http_log(
    State(cloud): State<Arc<CloudState>>,
    claims: Option<Extension<Claims>>,
) -> Response {
    let Some(Extension(c)) = claims else {
        return (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response();
    };
    if !operator_or_fleet(&c) {
        return (StatusCode::FORBIDDEN, "operator or fleet authority required").into_response();
    }
    let (transport_opened, transport_reused) = cloud
        .mesh
        .read()
        .clone()
        .map(|pool| pool.stats())
        .unwrap_or((0, 0));
    let l = lock_log();
    Json(json!({
        "enabled": enabled(),
        "validators": validators(),
        "quorum": quorum(),
        "round": l.inner.round,
        "parents": l.inner.parents,
        "proposals": l.inner.proposals.len(),
        "certificates": l.inner.certificates.len(),
        "applied": l.inner.applied.len(),
        "failed": l.inner.failed.len(),
        "kv": l.inner.kv.len(),
        "tombstones": l.inner.tombstones.len(),
        "apply_scans": APPLY_SCANS.load(Ordering::Relaxed),
        "apply_scanned": APPLY_SCANNED.load(Ordering::Relaxed),
        "apply_visited": APPLY_VISITED.load(Ordering::Relaxed),
        "apply_committed": APPLY_COMMITTED.load(Ordering::Relaxed),
        "transport": {
            "opened": transport_opened,
            "reused": transport_reused
        }
    }))
    .into_response()
}

pub fn routes() -> Router<Arc<CloudState>> {
    Router::new()
        .route(
            "/v1/consensus/v1/kv/:key",
            post(http_kv_put).get(http_kv_get),
        )
        .route("/v1/consensus/v1/log", get(http_log))
}

pub fn install(cloud: Arc<CloudState>, admin: Router) {
    set_admin_router(admin);
    spawn_applier(cloud);
}
