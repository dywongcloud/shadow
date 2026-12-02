//! JWT signing and verification for the admin/control API. Service tokens are HS256-signed with
//! `HIVE_JWT_SECRET`; the `tenant` claim (Clerk org id when Clerk is enabled, else a default)
//! scopes a token to a team. Dev-open default: with `HIVE_JWT_SECRET` unset verification is
//! skipped, and setting it enforces signed requests.

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

/// TTL (seconds) of a `mesh-internal` delegation token for one node-to-node forwarded call. It must
/// clear the mesh dial budget with headroom (`fetch_from_host` lets `gossip::request_to` run up to
/// 20 s, and a stale-hint fallback dial plus receiver queuing must not land an already-expired
/// token) without widening the replay window of a single-purpose token.
pub const MESH_DELEGATION_TOKEN_TTL_SECS: i64 = 90;

/// Unknown JWT claims are IGNORED on decode: this derive does not use deny_unknown_fields, so a
/// pre-roll token verifies unchanged and an OTP-satisfied token carrying the extra signed otp_at
/// claim still decodes into this exact struct. Deliberately NO otp_at field: see
/// issue_otp_satisfied. Every explicit Claims literal in gossip.rs therefore still compiles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// Subject: the user id, or `key:<id>` for a dashboard API key.
    pub sub: String,
    /// Tenant: the org/team id that scopes the token (multi-tenancy).
    pub tenant: String,
    /// TENANT-scoped role: `owner` | `admin` | `member` | `viewer` (`apikeys::MINTABLE_ROLES`);
    /// `service` only on a fleet token ([`is_fleet_service`]) or the workflow World's queue client
    /// token ([`is_queue_client`]), and never a team role. Never a platform-operator signal (see
    /// `platform_admin`).
    pub role: String,
    /// Expiry, unix seconds.
    pub exp: usize,
    pub iat: usize,
    /// Whether the subject is a genuine PLATFORM operator (an email in `HIVE_OWNER_EMAIL` or
    /// `HIVE_ADMIN_EMAILS`), independent of `role`: `role: "owner"` only means owner of `tenant`
    /// (every user owns their personal namespace). `require_operator()` gates on THIS field; legacy
    /// tokens without it deserialize to `false` (fail closed).
    #[serde(default)]
    pub platform_admin: bool,
    /// Verified account email from the dashboard's Clerk session. Only the
    /// internal-token-gated `/v1/token` mint writes it; service, API-key and
    /// pre-roll tokens leave it empty and fail closed against an email allowlist.
    #[serde(default)]
    pub email: String,
}

/// Subject of a mesh delegation token: a fleet node acting on the mesh's behalf, minted through
/// `issue` with [`MESH_SERVICE_ROLE`].
pub const MESH_INTERNAL_SUB: &str = "mesh-internal";
/// Role reserved for [`MESH_INTERNAL_SUB`] delegations. A tenant never carries it:
/// `apikeys::check_new_role` refuses to mint it and `api_key_claims` demotes a stored one through
/// `apikeys::effective_role`.
pub const MESH_SERVICE_ROLE: &str = "service";

/// THE predicate for "this caller is a fleet node", never a tenant: subject AND role of a mesh
/// delegation. The role alone is not proof (a role string is data a tenant can store), so every
/// fleet-internal gate asks this one question.
pub fn is_mesh_internal(claims: &Claims) -> bool {
    claims.sub == MESH_INTERNAL_SUB && claims.role == MESH_SERVICE_ROLE
}

/// Subject prefix of a runtime-artifact-transfer token (`mesh-node:<coordinator>`): a fleet node
/// acting for one transfer, minted through `issue` with [`MESH_SERVICE_ROLE`]
/// (`runtime_artifact_transfer` checks the coordinator and tenant inside).
pub const MESH_NODE_SUB_PREFIX: &str = "mesh-node:";

/// Subject of the workflow World's queue client token ([`issue_queue_client_token`]): the one
/// `service` claim that reaches a TENANT's workload (it sits in the project's env as
/// `HIVE_QUEUE_TOKEN`), so it is verified apart from the fleet's ([`verify_queue_client`]) and
/// the role matrix lets it call the queue and nothing else.
pub const QUEUE_CLIENT_SUB: &str = "world-queue-client";

/// "This caller is a fleet node": a mesh delegation or a transfer token, subject AND role. These are
/// the ONLY `service` claims [`verify`] accepts, so a `service` role string alone (data a tenant's
/// workload can carry around) opens nothing: the role matrix passes exactly these through.
pub fn is_fleet_service(claims: &Claims) -> bool {
    claims.role == MESH_SERVICE_ROLE
        && (claims.sub == MESH_INTERNAL_SUB || claims.sub.starts_with(MESH_NODE_SUB_PREFIX))
}

/// "This caller is a tenant workload's queue client": subject AND role of [`issue_queue_client_token`].
pub fn is_queue_client(claims: &Claims) -> bool {
    claims.sub == QUEUE_CLIENT_SUB && claims.role == MESH_SERVICE_ROLE
}

/// `raw` when it is a path on THIS origin, otherwise `fallback`: the only way a caller-supplied
/// return path may become a `Location` (the unlock and SSO flows redirect back to one).
///
/// A same-origin path is one leading `/` followed by neither `/` nor `\`, with no control character
/// anywhere. A `starts_with("//")` check is not enough: the WHATWG URL parser strips ASCII tab and
/// newline from ANY position and reads `\` as `/`, so `/\evil.example` and `/<TAB>/evil.example`
/// both resolve to `https://evil.example/`. Twin of `ui/lib/same-origin-path.ts`
/// (`sameOriginPath`): change them together.
pub fn same_origin_path<'a>(raw: &'a str, fallback: &'a str) -> &'a str {
    let mut chars = raw.chars();
    let path_absolute = chars.next() == Some('/') && !matches!(chars.next(), Some('/' | '\\'));
    if path_absolute && !raw.chars().any(char::is_control) {
        raw
    } else {
        fallback
    }
}

fn secret() -> Option<String> {
    std::env::var("HIVE_JWT_SECRET")
        .ok()
        .filter(|s| !s.is_empty())
}

pub fn enforced() -> bool {
    secret().is_some()
}

/// Issue a signed token valid for `ttl_secs`. `platform_admin` must be derived independently by the
/// caller (the backend's `owner_email` against the verified account email), never from a
/// client-supplied boolean.
pub fn issue(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
) -> anyhow::Result<String> {
    let key = secret().ok_or_else(|| anyhow::anyhow!("HIVE_JWT_SECRET not set"))?;
    issue_with_secret(sub, tenant, role, platform_admin, ttl_secs, &key)
}

/// Mint a HUMAN session token carrying the verified account email. Only
/// admin::mint_token calls this, behind `x-hive-internal`; a tenant never passes
/// an email straight to a verifier.
pub fn issue_with_email(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    email: &str,
) -> anyhow::Result<String> {
    let key = secret().ok_or_else(|| anyhow::anyhow!("HIVE_JWT_SECRET not set"))?;
    issue_with_secret_and_email(sub, tenant, role, platform_admin, ttl_secs, &key, email)
}

/// `issue` with an explicit signing secret (no env read) — the deterministic core,
/// used by `issue` and by tests that must not touch global process env.
pub fn issue_with_secret(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    key: &str,
) -> anyhow::Result<String> {
    issue_with_secret_and_email(sub, tenant, role, platform_admin, ttl_secs, key, "")
}

fn issue_with_secret_and_email(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    key: &str,
    email: &str,
) -> anyhow::Result<String> {
    let now = chrono::Utc::now().timestamp() as usize;
    let claims = Claims {
        sub: sub.into(),
        tenant: tenant.into(),
        role: role.into(),
        iat: now,
        exp: now + ttl_secs.max(1) as usize,
        platform_admin,
        email: email.trim().to_string(),
    };
    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(key.as_bytes()),
    )?;
    Ok(token)
}

/// The ONLY writer of the otp_at claim: admin::mint_token calls this after a verified OTP, a
/// one-use recovery code, or a signature-verified carry-forward of that SAME instant from the
/// prior login-session token. The otp_at value is the ORIGINAL unix-seconds verification
/// timestamp, never `now` and never taken from TokenReq, a header, a cookie or any other
/// UNVERIFIED client-supplied string; a carried value is read only through
/// verified_session_otp_at after auth::verify checks the HS256 signature and expiry. It is
/// emitted INSIDE the signed payload (HS256 covers it). Claims deliberately has no such field:
/// three explicit Claims literals in gossip.rs have no struct update, and serde ignores the extra
/// claim on decode, so every pre-roll token still verifies.
pub fn issue_otp_satisfied(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    otp_at: u64,
) -> anyhow::Result<String> {
    let key = secret().ok_or_else(|| anyhow::anyhow!("HIVE_JWT_SECRET not set"))?;
    issue_otp_satisfied_with_secret(sub, tenant, role, platform_admin, ttl_secs, otp_at, &key, "")
}

/// OTP-satisfied human mint: carries the same verified email as issue_with_email
/// so a 2FA login does not lose access to an email-gated node.
pub fn issue_otp_satisfied_with_email(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    otp_at: u64,
    email: &str,
) -> anyhow::Result<String> {
    let key = secret().ok_or_else(|| anyhow::anyhow!("HIVE_JWT_SECRET not set"))?;
    issue_otp_satisfied_with_secret(
        sub,
        tenant,
        role,
        platform_admin,
        ttl_secs,
        otp_at,
        &key,
        email,
    )
}

/// Deterministic core with an explicit signing key (no env read), used by issue_otp_satisfied
/// and by selftest_claim_roundtrip.
fn issue_otp_satisfied_with_secret(
    sub: &str,
    tenant: &str,
    role: &str,
    platform_admin: bool,
    ttl_secs: i64,
    otp_at: u64,
    key: &str,
    email: &str,
) -> anyhow::Result<String> {
    #[derive(Serialize)]
    struct OtpPayload<'a> {
        sub: &'a str,
        tenant: &'a str,
        role: &'a str,
        exp: usize,
        iat: usize,
        platform_admin: bool,
        otp_at: u64,
        #[serde(skip_serializing_if = "str::is_empty")]
        email: &'a str,
    }
    let now = chrono::Utc::now().timestamp() as usize;
    let payload = OtpPayload {
        sub,
        tenant,
        role,
        iat: now,
        exp: now + ttl_secs.max(1) as usize,
        platform_admin,
        otp_at,
        email: email.trim(),
    };
    Ok(encode(
        &Header::default(),
        &payload,
        &EncodingKey::from_secret(key.as_bytes()),
    )?)
}

/// PRIVATE raw JWT payload parse. This is NOT signature verification. Its ONLY caller is
/// step_up_claim, which demands a Claims value that verify / verify_with_secret (principal or
/// verified_session_otp_at) already produced from a checked signature. Never make this pub; never
/// call it on an unauthenticated raw token. A hive_ API key and the queue token have no JWT
/// payload and yield None.
fn otp_payload_claims(token: &str) -> Option<(String, u64)> {
    let payload = token.split('.').nth(1)?;
    let payload = payload.trim_end_matches('=');
    let raw = base64::Engine::decode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        payload,
    )
    .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let sub = v.get("sub")?.as_str()?.to_string();
    let at = v.get("otp_at")?.as_u64()?;
    Some((sub, at))
}

/// The step-up claim of an ALREADY-AUTHENTICATED request. verified is a Claims value returned by
/// principal (verify_with_secret / api_key_claims / verify_queue_client); requiring it is the
/// type-level proof that the token signature was checked BEFORE the payload is parsed. The parsed
/// payload sub MUST equal the verified principal sub, so a caller cannot hand a different token's
/// payload than the one principal authenticated. A missing otp_at yields None (fail closed).
pub fn step_up_claim(verified: &Claims, token: Option<&str>) -> Option<u64> {
    let (sub, at) = otp_payload_claims(token?)?;
    (sub == verified.sub).then_some(at)
}

/// Whether the presented bearer of an already-verified principal carries a fresh otp_at. Used by
/// the destructive 2FA handlers as defense in depth behind require_auth / admin_ingress.
pub fn fresh_step_up(verified: &Claims, headers: &axum::http::HeaderMap) -> bool {
    let token = extract_token(headers);
    let Some(at) = step_up_claim(verified, token.as_deref()) else {
        return false;
    };
    let now = hive_core::now_ms() / 1000;
    at <= now.saturating_add(60) && now.saturating_sub(at) <= crate::totp::STEP_UP_WINDOW_SECS
}

/// Live witness for the extra-claim contract, run by hive-cloud --totp-selftest. Uses a FIXED,
/// non-secret test key and explicit-key encode/decode, so no credential is read from the process
/// env, printed, or placed in argv. Proves: a pre-roll token has otp_at=None (fail closed); a
/// token carrying the extra signed claim STILL decodes into Claims (serde ignores unknown
/// fields); and step_up_claim reads Some(at) only from the latter.
pub(crate) fn selftest_claim_roundtrip() {
    const TEST_KEY: &str = "hive-totp-selftest-not-a-secret";
    let now = chrono::Utc::now().timestamp() as u64;
    let plain = issue_with_secret("u1", "t1", "viewer", false, 60, TEST_KEY).unwrap_or_default();
    let sat =
        issue_otp_satisfied_with_secret("u1", "t1", "viewer", false, 60, now, TEST_KEY, "")
            .unwrap_or_default();
    println!("decode_preroll_ok={}", verify_with_secret(&plain, TEST_KEY).is_ok());
    println!("decode_satisfied_ok={}", verify_with_secret(&sat, TEST_KEY).is_ok());
    println!("preroll_otp_payload={:?}", otp_payload_claims(&plain));
    println!("satisfied_otp_payload={:?}", otp_payload_claims(&sat));
    let verified = verify_with_secret(&sat, TEST_KEY).ok();
    println!(
        "step_up_claim_satisfied={:?}",
        verified.as_ref().and_then(|c| step_up_claim(c, Some(&sat)))
    );
}

/// The SINGLE carve-out, evaluated BEFORE any OTP is demanded. A verified, explicitly-asserted
/// HUMAN account is the only subject 2FA applies to. A fleet mesh-internal delegation (all 20
/// sites), the World queue client, a hive_ API key, an empty subject and the untagged sentinel are
/// NOT human and are NEVER asked for an OTP here: their own gates decide them, and demanding one at
/// the principal chokepoint would reject them fleet-wide. claims.role == "service" ALONE is not a
/// carve-out: is_fleet_service / is_queue_client both require subject AND role.
fn step_up_subject(claims: &Claims) -> Option<&str> {
    if is_fleet_service(claims)
        || is_queue_client(claims)
        || claims.sub.starts_with("key:")
        || claims.sub.is_empty()
        || claims.sub == "__untagged__"
    {
        return None;
    }
    Some(&claims.sub)
}

/// The otp_at of a PRIOR login-session token for the SAME sub, read only AFTER the REAL
/// HIVE_JWT_SECRET signature and expiry are verified by verify. admin::mint_token uses this for
/// the bounded session carry-forward (team switch, keeper refresh): it refuses a foreign sub, a
/// machine identity (the SINGLE step_up_subject carve-out) and any token without a signed otp_at.
/// FAILS CLOSED on a missing, invalid, expired, foreign or machine token; otp_payload_claims is
/// never reached with an unverified token, and the returned instant is the ORIGINAL one.
pub fn verified_session_otp_at(prior: &str, expected_sub: &str) -> Option<u64> {
    let claims = verify(prior).ok()?;
    if claims.sub != expected_sub {
        return None;
    }
    step_up_subject(&claims)?;
    step_up_claim(&claims, Some(prior))
}

/// Per-request 2FA step-up re-check. Called from BOTH require_auth and main::admin_ingress (both
/// authenticate through principal), so a leader-forwarded mutation cannot bypass it. An OTP is
/// demanded ONLY when step_up_subject yields a human sub AND a stored otp_required row exists;
/// an unreadable store row FAILS CLOSED. Reads and own-credential routes are never gated here.
pub fn step_up_ok(
    c: &crate::state::CloudState,
    claims: &Claims,
    method: &axum::http::Method,
    path: &str,
    otp_at: Option<u64>,
) -> bool {
    if !enforced() {
        return true;
    }
    if is_open_route(path) {
        return true;
    }
    if matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
        return true;
    }
    let Some(sub) = step_up_subject(claims) else {
        return true; // not a human account: no OTP demand here
    };
    let Some(required) = c.totp.otp_required_checked(sub) else {
        return false; // missing/unreadable store row: FAIL CLOSED
    };
    if !required {
        return true;
    }
    // A pre-roll token with no otp_at FAILS CLOSED on a 2FA account.
    let Some(at) = otp_at else {
        return false;
    };
    // The LOGIN-SESSION window, bounded from the ORIGINAL OTP instant. fresh_step_up alone keeps
    // STEP_UP_WINDOW_SECS: disabling 2FA still demands a code entered now.
    let now = hive_core::now_ms() / 1000;
    at <= now.saturating_add(60)
        && now.saturating_sub(at) <= crate::totp::session_step_up_secs()
}

/// Verify a token and return its claims.
pub fn verify(token: &str) -> anyhow::Result<Claims> {
    let key = secret().ok_or_else(|| anyhow::anyhow!("HIVE_JWT_SECRET not set"))?;
    verify_with_secret(token, &key)
}

/// `verify` with an explicit secret (no env read) — the deterministic core. A `service` claim is
/// accepted only for a FLEET identity ([`is_fleet_service`]): the queue client token and any other
/// `service` claim fail here, at the one decode every generic verification site shares (the preview
/// gate, the browser resolver, the mirror token, the ingress), so none of them can mistake it for a
/// tenant. [`verify_queue_client`] is the only way in for the queue client.
pub fn verify_with_secret(token: &str, key: &str) -> anyhow::Result<Claims> {
    let claims = decode_claims(token, key, true)?;
    if claims.role == MESH_SERVICE_ROLE && !is_fleet_service(&claims) {
        anyhow::bail!("a service claim is accepted only for a fleet identity");
    }
    Ok(claims)
}

fn decode_claims(token: &str, key: &str, check_expiry: bool) -> anyhow::Result<Claims> {
    let mut validation = Validation::default();
    validation.validate_exp = check_expiry;
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(key.as_bytes()),
        &validation,
    )?;
    Ok(data.claims)
}

const QUEUE_TOKEN_MAX_AGE_DEFAULT_SECS: i64 = 30 * 24 * 3600;

/// How long a queue client token may be used, counted from its `iat`: `HIVE_QUEUE_TOKEN_MAX_AGE_SECS`
/// (default 30 days, clamped to 1 h..=365 d), and also the lifetime it is issued with. A cap on the
/// AGE, not on `exp`, so the 365-day tokens issued before the cap are retired too.
pub fn queue_token_max_age_secs() -> i64 {
    std::env::var("HIVE_QUEUE_TOKEN_MAX_AGE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|secs| secs.clamp(3600, 365 * 24 * 3600))
        .unwrap_or(QUEUE_TOKEN_MAX_AGE_DEFAULT_SECS)
}

/// The workflow World's queue client token for `team`'s projects (`HIVE_QUEUE_TOKEN`): a `service`
/// claim the role matrix confines to `POST /v1/wqueue/enqueue`, valid for
/// [`queue_token_max_age_secs`] and re-issued by every workflow build and by the node's rotation of
/// live deployments (`world_queue::rotate_queue_tokens`).
pub fn issue_queue_client_token(team: &str) -> anyhow::Result<String> {
    issue(
        QUEUE_CLIENT_SUB,
        team,
        MESH_SERVICE_ROLE,
        false,
        queue_token_max_age_secs(),
    )
}

/// The claims of a queue client token that is still young enough to use: signature, `exp`, subject
/// AND role, never an operator, and an `iat` no older than [`queue_token_max_age_secs`]. `None` for
/// anything else.
pub fn verify_queue_client(token: &str) -> Option<Claims> {
    let key = secret()?;
    let claims = decode_claims(token, &key, true).ok()?;
    let now = chrono::Utc::now().timestamp();
    let issued = claims.iat as i64;
    (is_queue_client(&claims)
        && !claims.platform_admin
        && issued <= now + 60
        && now - issued <= queue_token_max_age_secs())
    .then_some(claims)
}

/// The claims of a queue client token THIS platform signed, whatever its age or expiry: what the
/// rotation asks of a token already sitting in a deployment's env. `None` for anything that is not
/// a validly signed queue client token.
pub fn queue_token_claims_ignoring_age(token: &str) -> Option<Claims> {
    let key = secret()?;
    let claims = decode_claims(token, &key, false).ok()?;
    (is_queue_client(&claims) && !claims.platform_admin).then_some(claims)
}

/// The authenticated principal of a bearer: a platform JWT, a dashboard API key, or the queue
/// client token. `require_auth` and the regional ingress (`main::admin_ingress`) both ask it, so
/// the ingress cannot accept a credential the node would refuse, or the reverse.
pub fn principal(state: &crate::state::CloudState, token: &str) -> Option<Claims> {
    verify(token)
        .ok()
        .or_else(|| api_key_claims(state, token))
        .or_else(|| verify_queue_client(token))
}

/// Extract a platform JWT: `Authorization: Bearer` first, else the `hive_jwt` cookie, which lets
/// the self-hosted dashboard carry the token httpOnly over the same-origin `/cloud` rewrite (no
/// token in browser JS, no CORS).
pub fn extract_token(headers: &axum::http::HeaderMap) -> Option<String> {
    if let Some(bearer) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Some(bearer);
    }
    let cookie = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())?;
    cookie.split(';').find_map(|kv| {
        let kv = kv.trim();
        kv.strip_prefix("hive_jwt=")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

/// Resolve a bearer that is a dashboard-issued API key (`hive_…`, see `apikeys.rs`) into
/// synthesized tenant-scoped [`Claims`], so the CLI/SDK credential clears the same mutation gates
/// as a platform JWT. `platform_admin` is always false: a key scopes to its team, never to operator
/// authority, and its role is `apikeys::effective_role` of the stored one, so a key can never
/// authenticate as the mesh's `service` role whatever was stored.
pub fn api_key_claims(c: &crate::state::CloudState, token: &str) -> Option<Claims> {
    if !token.starts_with("hive_") {
        return None;
    }
    let k = c.apikeys.verify(token)?;
    // A dashboard API key is never a 2FA-satisfied principal.
    if c.totp.api_key_blocked(&k.id, &k.team, k.created_ms) {
        return None;
    }
    let now = chrono::Utc::now().timestamp() as usize;
    Some(Claims {
        sub: format!("key:{}", k.id),
        tenant: k.team,
        role: crate::apikeys::effective_role(&k.role).to_string(),
        iat: now,
        exp: now + 3600,
        platform_admin: false,
        email: String::new(),
    })
}

/// Routes that carry their OWN credential, so a mutation to them needs no platform JWT or API key
/// and each fails closed in its own handler: `/healthz`; `/v1/token` (the mint); the GitHub and
/// Stripe webhooks (their own HMAC signature); `/v1/zkauth/{register,preview-proof,project-team}`
/// (the dashboard's server-to-server `x-hive-internal` secret, `zkauth::internal_ok`);
/// `/v1/browser/admissions` (`admit()` through `fresh_user_claims`; the item routes stay gated);
/// `/v1/sqlite/` (the database's own bearer, checked in `hrana.rs`); `/v1/browser-db/` (the
/// project's `browser_db_rest` bearer); `/v1/drive/webdav/` (HTTP Basic, verified by
/// `drive_webdav.rs` before any filesystem call); `/v1/scim/v2/` (the team's SCIM bearer, resolved
/// by `enterprise_api::scim_auth`: an IdP's directory sync carries no platform JWT). The SAML ACS
/// is deliberately NOT here: its handler verifies no signature.
///
/// THE one list: `require_auth` and `main::admin_ingress` (which rejects an unauthenticated
/// mutation before forwarding it to the leader) both ask it, so they cannot disagree about which
/// routes may skip the gate.
pub fn is_open_route(path: &str) -> bool {
    path == "/healthz"
        || path == "/v1/token"
        || path == "/v1/git/webhook"
        || path == "/v1/billing/webhook"
        || path == "/v1/zkauth/register"
        || path == "/v1/zkauth/preview-proof"
        || path == "/v1/zkauth/project-team"
        || path == "/v1/browser/admissions"
        || path.starts_with("/v1/sqlite/")
        || path.starts_with("/v1/browser-db/")
        || path.starts_with("/v1/drive/webdav/")
        || path.starts_with("/v1/scim/v2/")
}

/// Auth middleware. With a JWT secret configured a mutation (POST/PUT/DELETE/PATCH) needs a valid
/// bearer and reads always pass; without one nothing is enforced (dev mode) and the middleware only
/// binds claims.
///
/// Whenever a valid platform JWT or dashboard API key is presented (read or write) its verified
/// [`Claims`] go into the request extensions (in-process only, never client-settable), so handlers
/// resolve the tenant from the cryptographically-bound `tenant` claim, never from the spoofable
/// `x-hive-team` header. A JWT wins over an API key (tenant-scoped, never `platform_admin`); key
/// claims bind even in dev, since key verification is a self-contained hash lookup.
///
/// Routes carrying their OWN credential skip the mutation gate ([`is_open_route`]) and each fails
/// closed in its own handler.
///
/// Every other authenticated request, a read included, then meets the team-role matrix
/// ([`crate::roles::gate`]): this is the ONE place a role is decided, so no handler can forget it
/// (a fleet token passes it, the workload's queue client token is confined to the queue, any other
/// `service` claim is refused).
///
/// A GET/HEAD is never rejected for missing auth, but an unauthenticated one on a non-exempt route
/// resolves to `admin::ANON_TENANT` (a namespace that owns nothing) and is stamped `x-hive-anon:
/// 1`, which `ui/lib/api.ts` treats like a 401/403: a real 200 with an empty body would otherwise
/// read as "you have zero X" after the session expired.
pub async fn require_auth(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::state::CloudState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let token = extract_token(req.headers());
    let claims = token.as_deref().and_then(|t| principal(&state, t));
    let authed = claims.is_some();
    if let Some(c) = &claims {
        req.extensions_mut().insert(c.clone());
    }
    if !enforced() {
        return next.run(req).await;
    }
    let method = req.method().clone();
    let is_mutation = matches!(method.as_str(), "POST" | "PUT" | "DELETE" | "PATCH");
    let open = is_open_route(req.uri().path());
    if let Some(c) = claims.as_ref().filter(|_| !open) {
        if let Err(refusal) = crate::roles::gate(c, &method, req.uri().path()) {
            return refusal.into_response();
        }
    }
    if !is_mutation || open {
        let mut resp = next.run(req).await;
        if !authed && !open {
            resp.headers_mut()
                .insert("x-hive-anon", axum::http::HeaderValue::from_static("1"));
        }
        return resp;
    }
    if authed {
        if let Some(c) = claims.as_ref() {
            let otp_at = step_up_claim(c, token.as_deref());
            if !step_up_ok(&state, c, &method, req.uri().path(), otp_at) {
                return (StatusCode::FORBIDDEN, "2fa_step_up_required").into_response();
            }
        }
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, "missing or invalid bearer token").into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::extract_token;
    use axum::http::{header, HeaderMap, HeaderValue};

    #[test]
    fn extracts_bearer_then_cookie() {
        // Bearer present → used.
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc.def.ghi"),
        );
        assert_eq!(extract_token(&h).as_deref(), Some("abc.def.ghi"));

        // No bearer, hive_jwt cookie among others → cookie value used.
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("foo=1; hive_jwt=tok123; bar=2"),
        );
        assert_eq!(extract_token(&h).as_deref(), Some("tok123"));

        // Bearer wins over cookie.
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer BEAR"),
        );
        h.insert(header::COOKIE, HeaderValue::from_static("hive_jwt=COOK"));
        assert_eq!(extract_token(&h).as_deref(), Some("BEAR"));

        // Neither → None. Empty bearer → None (falls through, no cookie).
        assert_eq!(extract_token(&HeaderMap::new()), None);
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert_eq!(extract_token(&h), None);
    }
}
