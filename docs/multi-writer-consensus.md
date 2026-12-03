# Opt-in multi-writer quorum control plane

Status: implemented locally, NOT pushed and NOT rolled. Operator word is required for any production roll.

## Why this exists

The operator explicitly overrode docs/narwhal-consensus-verdict.md's earlier
DO-NOT-ADOPT verdict. That verdict remains a correct description of the old
trade: a consensus log adds a replication substrate. The new capability is
multi-writer fault tolerance, so the maintenance surface is accepted knowingly.

## Shape

- HIVE_CP_MULTI_WRITER=1 enables the path. Default 0 leaves the strict owner
  chain, may_act, leader forwarding and wholesale store-sync adoption unchanged.
- HIVE_CONSENSUS_VALIDATORS (default HIVE_CP_OWNER_CHAIN) is the validator set.
  At least 4 validators are required; f=(n-1)/3 and quorum=2f+1.
- Narwhal-style proposal DAG: each proposal carries BLAKE3 digest, round,
  control-plane epoch, bounded sorted causal parent hints, verified JWT claims,
  an HMAC-SHA256 claims binding, method, path and body. Parent hints are not a
  local-state precondition: a restarted validator has an empty commit log and
  must still vote. Safety stays in the signed proposal, quorum certificate and
  deterministic KV convergence.
- Tusk-style commit: short-lived signed mesh votes from distinct validators are
  collected with BoundedRound; a certificate commits only with quorum distinct
  votes. Quorum failure HOLDS fleet-wide and never applies locally.
- consensus_log is a MERGE_STORES store. Only verified KV rows and permanent
  tombstones cross store-sync; proposals, certificates, applied marks, round
  and parents are local commit-log state and are never adopted from a peer.
  Future-dated rows/tombstones are refused and equal timestamps resolve by a
  BLAKE3 row rank, so peer order cannot change the winner. A failed committed
  application stays failed and returns 500 until corrected; it is never marked
  applied. Concurrent conflicting writes to one key resolve by the same
  updated_ms + BLAKE3 row-rank rule as store-sync adoption, so every validator
  converges to one value. Absence never erases a row.
  wholesale_adoption_permitted returns false whenever multi-writer is enabled.
- Eligible admin mutations are intercepted in admin_ingress and applied through
  the quorum path. A dedicated /v1/consensus/v1/kv/:key route is the local live
  witness surface. Other routes remain on the single-writer path in this stage.
- BillingMeter, DNS/ACME, domain verification, guardian reap, node-death
  relocation and other externally-constrained or destructive jobs stay on the
  strict owner chain.

## Security gates preserved

- Tenant comes from the verified JWT claim; ANON_TENANT and UNTAGGED_TENANT are
  refused before a proposal is built.
- Gossip arms require require_mesh_rpc(Some("mesh")), a verified iroh signer in
  HIVE_TRUSTED_NODE_IDS, and a signer whose registry name is a validator.
- Votes carry a signed short-lived mesh token and an HMAC-SHA256 binding over
  digest, voter, token and endpoint signer. Replay is bounded by exp and the
  control-plane epoch.
- No bearer token is stored in the replicated log. Each node re-mints a
  90-second human token from MAC-bound claims when it applies a committed admin
  mutation; 2FA otp_at is preserved through issue_otp_satisfied_with_email.
- Content identity is BLAKE3; security bindings are HMAC-SHA256. Transport
  identity stays classical iroh endpoint ids.
- No test files, no secrets in code, no unchecked request-path panics.

## Performance verification

A four-process loopback witness measured end-to-end POST latency at 1, 8 and
32 concurrent writers, 120 samples each. Baseline p50/p95/p99 was
5.751/11.287/16.062 ms, 12.771/23.976/48.238 ms and
51.588/75.267/105.832 ms with zero HOLD and 120/120 success at every level.
Transport opened 3 trunks and reused them 2184 times. The applier scanned
8876 certificate entries for 120 commits, so apply_pending now drains a
node-local pending-digest queue on bulkhead; optimized apply scans 112 entries
with the same 120/120 success and zero HOLD. Optimized p50/p95/p99 is
7.284/15.245/22.194 ms, 13.809/30.641/47.576 ms and
47.247/71.276/106.191 ms. Low-concurrency tail latency is not claimed as a
speedup; the measured win is removal of repeated full-log scans. compact vote
encoding and cross-writer batching were rejected because they would change the
vote MAC preimage or give fewer than 2f+1 independent votes to a mutation.

## Live verification

Four local hive-cloud processes on distinct loopback ports and data dirs, with a
shared HIVE_JWT_SECRET, HIVE_INTERNAL_TOKEN, HIVE_TRUSTED_NODE_IDS and addressed
HIVE_BOOTSTRAP_PEERS. POST /v1/consensus/v1/kv/probe on any validator must
gather 3-of-4 votes, commit, and answer the same value on all four nodes. A
proposal with only two reachable validators must answer 503 HOLD and leave every
node unchanged.

RESULT PASS exit_code=0 converged=4/4 commit=200 gets=4/4 hold=503
hold_get=404. The proposer's commit response may say already=true because the
bulkhead applier can legitimately land before submit returns; the replicated
value on all four validators is the commit witness.

## Partition recovery

A restarted validator has no in-memory certificates. Requiring every causal
parent digest to name a certificate in the receiver's local log made restarted
validators answer an error instead of a vote, so two live validators could never
reach 2f+1. verify_proposal now bounds parent hints to the quorum size and
requires each to be a unique, sorted, lowercase BLAKE3 digest; it never adopts
remote log metadata. A live four-process witness stops two validators, confirms
HOLD, restarts them, confirms all four nodes report 3/3 direct peers and
isolated=false, then commits a new key and reads the same value on all four.
The rebuilt pressure battery passes 10/10, including partition_recovery_commit
and partition_hold_no_orphan with 4/4 404 reads for the HOLD key.

## Adversarial audit hardening

A bounded gm agent swarm surfaced that the first snapshot/adopt path trusted
peer-supplied proposals, certificates and applied marks, and that equal
updated_ms could depend on peer order. Both are fixed at the shared primitive:
SyncedKv is the only store-sync payload, remote log metadata is ignored,
implausibly-future clocks are refused, tombstones are permanent, and equal
timestamps resolve deterministically by BLAKE3 row rank. A subsequent pressure
battery also found that a malformed committed body could be marked applied by
the bulkhead applier before the submit response; failed applications now stay
failed and return 500. A concurrent-conflicting-writer pressure test then found
that equal-timestamp local commits could diverge by arrival order; the shared
row-rank predicate now governs both local commits and store-sync adoption. The
swarm itself was stopped on a canary after two structured audit results; no
synthesis/critic verdict is claimed.

## Held items

- Fleet roll of HIVE_CP_MULTI_WRITER=1 requires a fresh operator word.
- Extending eligible mutations beyond project env, team settings and the witness
  KV route is a subsequent stage; each new route needs its own idempotency proof.
- Full Tusk asynchronous common-coin ordering is not claimed: this stage uses
  bounded causal-parent hints and quorum certificates.
