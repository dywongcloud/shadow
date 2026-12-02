//! Isolation-backend identity: the ONE vocabulary every gate uses.
//!
//! A node advertises exactly one identity in `NodeInfo::backend`. Gates that
//! key on that string must use these predicates, never a bare comparison, so
//! adding an identity cannot silently open placement, store-sync, build or
//! sandbox admission. The mesh is mixed-version: an unknown or empty identity
//! opens NONE of those predicates (fail closed), never an isolated one.
//!
//! `litebox-macos` is the NATIVE macOS lane (`hive_backend::litebox_macos`),
//! a userspace Linux ABI in a guest with a Seatbelt tenant boundary. It is NOT
//! the Linux Litebox backend: `HIVE_LITEBOX_VERIFIED` stays unset on Darwin
//! because that flag selects the Linux backend, which does not exist there.
//! macOS Litebox has `start_function` only; builds stay on the bare host. It
//! has NO guest `exec_command` lane, so `/v1/sandbox` keeps refusing on it,
//! exactly as it refuses on `mock`.

pub const MOCK: &str = "mock";
pub const LITEBOX: &str = "litebox";
pub const LITEBOX_MACOS: &str = "litebox-macos";
pub const FIRECRACKER: &str = "firecracker";

/// Backends whose BUILD lane runs directly on the host (no BuildExecutor).
/// macOS Litebox's lane is `start_function` only; builds stay on the bare host.
pub fn builds_on_host(backend: &str) -> bool {
    matches!(backend, MOCK | LITEBOX | LITEBOX_MACOS)
}

/// Laptop-class / non-isolated placement fallback: a healthy node with this
/// identity stays schedulable, never pulls LARGE stores, and never claims a
/// guest rootfs. macOS Litebox is NOT Firecracker/gVisor isolation, so it must
/// never be admitted by `eligible()` as an isolated backend.
pub fn is_mock_like(backend: &str) -> bool {
    matches!(backend, MOCK | LITEBOX_MACOS)
}

/// Backends with a real guest `exec_command` lane (sandbox commands).
/// macOS Litebox has `start_function` only and stays OUT of this set: a
/// pre-upgrade peer and an unknown identity also stay out (fail closed).
pub fn sandbox_exec_capable(backend: &str) -> bool {
    matches!(backend, FIRECRACKER | LITEBOX)
}

/// Linux LiteboxBackend image references are retired only for the Linux
/// backend; macOS Litebox app bytes live in MockBackend's runtime-artifact
/// receipts, never in `litebox-images-v1/refs`.
pub fn linux_litebox(backend: &str) -> bool {
    backend == LITEBOX
}
