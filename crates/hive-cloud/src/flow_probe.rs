//! Operator diagnostic (same family as --node-probe / --vue-probe): execute the
//! REAL flow-control primitives with the numbers measured on the fleet during
//! the 2026-11-26 chain-head disk incident. Starts no node, binds no port and
//! writes nothing. Non-zero exit unless every primitive decides correctly.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use hive_backend::litebox::{artifact_build_admissible, superseded_runtime_keys};

const MIB: u64 = 1024 * 1024;

pub async fn run() -> Result<()> {
    // Conservation of the runtime-archive store: one live key per runtime kind.
    // These are the exact keys read off the chain head's image references.
    let v22 = "node:/usr/bin/node-22";
    let v24 = "node:/usr/local/node-v24.22.3-linux-x64/bin/node";
    let bun = "bun:/usr/local/bin/bun";
    let mut runtimes: BTreeMap<String, u8> = BTreeMap::new();
    for (key, value) in [(v22, 1_u8), (v24, 2), (bun, 3)] {
        runtimes.insert(key.to_string(), value);
    }
    let retired = superseded_runtime_keys(&runtimes, v24);
    if retired != vec![v22.to_string()] {
        bail!("upgrade direction retired {retired:?}, expected only the v22 key");
    }
    let reverse = superseded_runtime_keys(&runtimes, v22);
    if reverse != vec![v24.to_string()] {
        bail!("revert direction retired {reverse:?}, expected only the v24 key");
    }
    for key in &retired {
        runtimes.remove(key);
    }
    if !superseded_runtime_keys(&runtimes, v24).is_empty() {
        bail!("retirement is not idempotent");
    }
    if !runtimes.contains_key(bun) || !runtimes.contains_key(v24) {
        bail!("retirement removed a live key: {:?}", runtimes.keys());
    }
    if !superseded_runtime_keys(&runtimes, "malformed-key").is_empty() {
        bail!("a key with no kind separator retired something");
    }
    println!(
        "RESULT runtime_keys=PASS upgrade_retired=1 revert_retired=1 other_kind_kept=1 idempotent=1 malformed_retires=0"
    );

    // Capacity: an archive is admitted only when it fits ABOVE the floor.
    let floor = 3 * 1024 * MIB;
    let archive = 334 * MIB;
    let full_refused = !artifact_build_admissible(0, archive, floor);
    let thin_refused = !artifact_build_admissible(2_396 * MIB, archive, floor);
    let roomy_admitted = artifact_build_admissible(9 * 1024 * MIB, archive, floor);
    let overflow_refused = !artifact_build_admissible(u64::MAX - 1, u64::MAX, floor);
    if !(full_refused && thin_refused && roomy_admitted && overflow_refused) {
        bail!(
            "archive headroom decided wrongly: full_refused={full_refused} thin_refused={thin_refused} roomy_admitted={roomy_admitted} overflow_refused={overflow_refused}"
        );
    }
    println!(
        "RESULT archive_headroom=PASS full_refused=1 thin_2396mib_refused=1 roomy_admitted=1 overflow_refused=1 floor_mib={}",
        floor / MIB
    );

    // The live probe both backends share: bytes an unprivileged writer can use.
    let available = hive_backend::disk_available_bytes(&std::env::temp_dir());
    println!(
        "RESULT disk_probe=MEASURED available_mib={} admits_334mib_archive={}",
        available / MIB,
        artifact_build_admissible(available, archive, floor)
    );

    // Feedback stability: retries back off while failing and recover on success.
    let schedule: Vec<u64> = (0..7)
        .map(|failures| crate::contract_flush_retry_secs(5, failures))
        .collect();
    if schedule != [5, 10, 20, 40, 60, 60, 60] {
        bail!("contract flush backoff schedule is {schedule:?}");
    }
    if crate::contract_flush_retry_secs(120, 9) != 120 {
        bail!("an operator interval above the ceiling was shortened");
    }
    if crate::contract_flush_retry_secs(0, 0) != 1 {
        bail!("a zero interval did not clamp to one second");
    }
    println!(
        "RESULT flush_backoff=PASS schedule={schedule:?} healthy_interval=5 operator_interval_kept=1"
    );

    // Placement: a measured disk is never the 0 = UNKNOWN sentinel.
    let measured_gb = crate::resources::disk_free_gb();
    if measured_gb == 0 {
        bail!("disk probe returned the UNKNOWN sentinel on a host with disks");
    }
    println!("RESULT placement_disk=PASS measured_gb={measured_gb} never_unknown_when_probed=1");

    println!("FLOW_PROBE=PASS");
    Ok(())
}
