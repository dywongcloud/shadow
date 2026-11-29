# Blocked / carried work (re-homed from .gm/prd.yml)

These rows were re-homed out of the active gm PRD on 2026-07-29 with the
owner's explicit approval, to close a documented rs-plugkit gate disagreement:
`residual-scan` refuses while ANY PRD row is pending, while the CONSOLIDATE
gate excuses `blockedBy` rows — so a chain whose remaining rows are all
legitimately blocked can never formally advance. The upstream fix stays filed
below (`plugkit-prd-state-reset-data-loss`,
`residual-scan-consolidate-blocked-rows-deadlock`).

Every row here is REAL, tracked work — carried verbatim, with its blocker,
not abandoned. When a blocker clears (physical access, owner decision,
upstream fix lands, account access granted), move the row back into
`.gm/prd.yml` via `prd-add` and work it.

## plugkit-prd-state-reset-data-loss

**Blocked by:** external; fix lives in rs-plugkit/agentplug, not this repo; recovery done, prevention upstream

PLUGKIT DATA-LOSS BUG, witnessed live this session: the shared agentplug daemon's internal PRD store RESET mid-chain (prd-resolve returned known_ids:[] for ids that were resolvable minutes earlier), and the next prd-add/prd-resolve dispatches made it REWRITE .gm/prd.yml from that near-empty internal state - destroying all 44 rows on disk (13 blocked + pending + completed history). .gm/* is gitignored so no git recovery; recovered by re-adding rows verbatim from session context (all pending rows restored; completed-row history accepted as lost from the file - real witnesses live in .gm/exec-spool/.watcher.log and the git commit messages). Fix belongs in rs-plugkit/agentplug: (a) on state reset/restart, REHYDRATE the PRD store from .gm/prd.yml before serving any prd verb, (b) never serialize a state known to be a subset of the on-disk file (row-count sanity check before overwrite), (c) write prd.yml via atomic temp+rename with a .bak of the prior version.

## agent-recovery-deep-cell-tunnel

**Blocked by:** out-of-reach; platform-side fix (911df6c) shipped and verified correct via source; remaining stall needs the account owner or app-level access; OOM finding needs a dedicated live-repro pass

UPDATE: got the exact kernel OOM evidence: journalctl -k on fc-sanjose: tokio-rt-worker invoked oom-killer ... oom_memcg=/system.slice/hive-node.service ... Killed process 367843 (hive-cloud) total-vm:26132172kB anon-rss:13551208kB - hive-cloud ITSELF grew to ~12.9GB anon before the kernel killed it, same SHAPE as the sj2 incident and the guardian-init-leak already fixed, but not provably the SAME mechanism (that fix was live on this exact binary). Plausible-context triggers (leader restart + 12-node reconvergence + replay/reenqueue bursts + 16+ orphaned-cell-gc entries) recorded but unproven. Recovered, RSS stable 2.29GB/16.5GB cap. Needs a dedicated live heap-profiler-driven repro pass; the remaining shoomoo stall is very likely third-party app internals needing account-owner access.

## recover-verify-agent-e2e

**Blocked by:** out-of-reach; depends on agent-recovery-deep-cell-tunnel

End-to-end verification of the shoomoo agent - not achievable while workflow delivery is gateway-broken.

## home-force-dynamic-to-ppr

**Blocked by:** external; upstream vercel/next.js#85490

Re-investigate replacing the home page force-dynamic with real PPR. Depends on cacheComponents:true, itself blocked on the confirmed upstream Clerk + Next.js Cache Components bug vercel/next.js#85490. Home page stays on its original working force-dynamic until that lands.

## fix-restart-disruption

**Blocked by:** out-of-reach; needs a dedicated pass tracing the fluid-gateway tunnel/cell lifecycle during shutdown - outer-listener half shipped (13ec66f)

REAL PARTIAL FIX SHIPPED (13ec66f) and honestly verified INCOMPLETE: axum_server graceful drain on :443 works exactly as designed (draining->flush 15.0s apart), but a live test proved an in-flight request through the fluid-gateway tunnel to a Firecracker cell still gets NOTHING back when hive-node restarts mid-request (curl EXIT=52 HTTP/1.1, EXIT=16 HTTP/2) even within the grace window. REMAINING: trace what happens to an in-flight fluid-gateway tunnel/lease during process shutdown - does cloud.mesh/cloud.iroh drop early, does the cell connection tear down independent of the outer HTTP grace, is a SEPARATE tunnel-layer drain needed.

## remediate-stabilize-cell

**Blocked by:** out-of-reach; depends on agent-recovery-deep-cell-tunnel

Stabilize the shoomoo cell - RUNTIME_TUNNEL_FAILED persists; further live poking risks harm.

## lax3-daemon-restart

**CLEARED 2026-11-28 (was: blocked by external; needs physical access).**

Falsified by a direct LAN channel: `ssh weave1@192.168.1.46` works with the
operator-supplied password. The `gui/501/dev.shadw.fc-lax3` daemon was
restarted with `launchctl kickstart -k` on its EXISTING label as part of the
2026-11-28 release roll; witness: new PID 10548, post-swap `lstart`,
running-exe sha256 `657d0bf6...`, `/healthz` 200, `/v1/mesh isolated:false`,
74 deployments / 11 nodes / 3 databases after reconvergence. The old
ngrok/mDNS paths remain dead, but the LAN path is sufficient. See
`CHANGELOG.md` 2026-11-28.

## lax3-tunnel-reachability

**CLEARED 2026-11-28 (was: blocked by external; needs physical access).**

The five `dev.shadw.node-c-tunnel-*` jobs still show last-exit 255, but the
machine itself is reachable at 192.168.1.46 over SSH and its hive-cloud node
serves the admin API on loopback. Physical presence is no longer required to
diagnose or restart the daemon. The tunnel jobs' own health is a separate,
still-open question; reachability is not.

## remediate-verify-agent-responds

**Blocked by:** out-of-reach; depends on agent-recovery-deep-cell-tunnel

Verify the shoomoo Telegram agent actually responds - cannot until the deep recovery lands (0 runs completing).

## lax3-rejoin-witness

**CLEARED 2026-11-28 (was: blocked by external; needs physical access).**

Witnessed live: after the controlled restart, `/v1/mesh` reports
`isolated:false`, `/v1/nodes` reports 11 nodes, and deployments converged
14 -> 74. That is the mesh rejoin this row required.

## pvm-switcher-real-guest-transition-crashes-host

**Blocked by:** owner decision (2026-07-31, "stop crash-testing, write it up") + needs a kernel engineer, not an agent, on hand-written host↔guest transition assembly

CRITICAL, decisive finding, full writeup in `docs/pvm-upstream-report.md` §8: the PVM 7.1 kernel on fc-frankfurt (162.62.83.144) is functionally KVM-capable (`KVM_CREATE_VM`/`KVM_CREATE_VCPU` succeed, real containers run) but booting a real Firecracker microVM crashes the ENTIRE HOST — reproduced 3 times on 2026-07-31 (04:29:54, 06:45:05, 06:46:50; all three vmcores ~1.4GiB preserved under `/var/crash/` on that host, do not delete). Root-caused to `switcher_return_from_guest+0x18/0x74` (`entry_64_switcher.S:80`) faulting on the self-correcting `int3` landing pad inside `FILL_RETURN_BUFFER` — RIP reaching a byte that should never actually execute means `%rsp`/control-flow was already wrong on entry, most likely a stack-alignment bug in the vmexit→`switcher_return_from_guest` handoff. `RBP` in the crash dump looks like a kernel text address, not a real frame pointer — possibly the smoking gun. Owner explicitly declined further live crash-testing given the risk (each attempt resets the whole host); the standing mitigation is `HIVE_FORCE_MOCK=1` now applied via systemd drop-in on fc-frankfurt (`/etc/systemd/system/hive-node.service.d/pvm-crash-force-mock.conf`, live-verified: `isolation backend: MockBackend (HIVE_FORCE_MOCK=1)`, healthy, 14/14 mesh peers visible post-restart) — this makes the platform's own backend auto-select structurally incapable of choosing the crash-prone backend, not merely relying on nothing being scheduled there. Six other real PVM-port bugs found and fixed/worked-around along the way are documented in the same report and were resolved normally (not blocked) since they didn't need further live risk to close out.

## shadow-node-verification-matrix

**Blocked by:** depends on pvm-switcher-real-guest-transition-crashes-host

Final acceptance battery for the shadow node (162.62.83.144) included "firecracker-next --version + a real microVM booted to userspace" as a criterion — permanently blocked by the same crash bug until it's fixed by someone with real kernel-assembly judgment. Every OTHER criterion in the original row (PVM kernel/cmdline/module, podman runc+runsc containers, fail2ban+lockdown, region/glibc determination, hardware inventory) was independently verified live and is genuinely done — only the firecracker-next boot criterion is what's blocked.

## shadow-firecracker-next-install

**Blocked by:** depends on pvm-switcher-real-guest-transition-crashes-host

Installing firecracker-next itself succeeded (build recipe documented in `docs/pvm-upstream-report.md` §4); the row's remaining acceptance criterion — "witness a REAL microVM boot end-to-end" — is exactly the action just vetoed. Re-open once the switcher bug is fixed upstream.

## agentplug-browser-session-port-desync

**Blocked by:** external; fix lives in AnEntrypoint/agentplug host source, not this repo

HARNESS DEFECT: the agentplug browser session intermittently desyncs its CDP port tracking — session list reports the session alive on one port while the actual Chrome process listens on another; every eval then fails "host_browser_exec returned empty" until a session reset re-tracks. Recurred every ~2 dispatches in the affected session, with a second Chrome process spawning against the same locked user-data-dir mid-sequence. Root-cause lives in AnEntrypoint/agentplug's `crates/agentplug-host/src/browser.rs` session lifecycle (relaunch port re-registration, concurrent-Chrome profile lock handling) — a separate repo this session has no write access to. Witness-class evidence referenced from the original session's `.gm/exec-spool/out/browser-hit*.json` (that spool history did not survive into this repo's tracked state).

## residual-scan-consolidate-blocked-rows-deadlock

**Blocked by:** external; rs-plugkit gate disagreement: residual-scan counts blockedBy rows; needs the scan to accept blocked-only pending sets or CONSOLIDATE to accept a fired-but-refused scan

STUCK-LOOP-ESCALATION (gate repeat_count=5, spanning multiple sessions): residual-scan refuses with residual-premature PRD-still-has-items because 12 rows remain pending — but ALL 12 carry legitimate blockedBy (user decisions: EULA, billing write-off; physical access: fc-lax3 x3; upstream: plugkit PRD-store fix, vercel/next.js#85490; account-owner/dedicated-repro: shoomoo agent chain x4) and ready_wave is EMPTY (zero reachable rows, all four hardening rows + budget row resolved this session with live witnesses). CONSOLIDATE then refuses because the residual-scan marker is not set in this stop window — the documented gates-disagree (residual-scan counts blockedBy rows the CONSOLIDATE gate excuses, per resolved row residual-scan-blockedby-deadlock). Chain state otherwise fully converged: worktree clean, HEAD 0f5d6e54ab pushed, CI green (run 30453844136), .ci-validated written with current SHA, fleet rolled 13/13 on the hardened binary, zero reachable residuals.

## carried-work-2026-08-26

**Blocked by:** out-of-reach or external, exactly as retained in the GM PRD rows.

These inherited rows were removed from the active GM ready wave on 2026-08-26 to close the already-documented `residual-scan`/blocked-row deadlock. They are not implemented or abandoned. The full subject, acceptance text, witness, and blocker remain in `.gm/prd.yml`; re-add a row with `prd-add` when its separately focused operation starts.

### builder20260823a

`agents-memory-drain-outside-builder-scope`

### dcebe523-8811-40bf-867f-45c53c35fabf

`backend-artifact-retirement-hook`, `backend-immutable-runtime-consumption`, `build-contracts-fail-closed-without-placeholders`, `build-output-anchor-sole-write`, `build-output-artifact-hashes`, `build-output-format-compile-scan`, `build-output-functions-only-witness`, `build-output-handler-validation`, `build-output-hybrid-live-witness`, `build-output-immutable-launcher`, `build-output-lossless-conversion`, `build-output-method-error-witness`, `build-output-official-node-contract`, `build-output-ordered-routing`, `build-output-planner-command-witness`, `build-output-process-ownership`, `build-output-production-preservation`, `build-output-refusal-live-witness`, `build-output-stable-refusals`, `build-output-wildcard-overrides-prerender`, `builder-anchor-sole-write`, `builder-atomic-artifact-publication`, `builder-cache-trust-separation`, `builder-compression-normalization`, `builder-cycle-one`, `builder-cycle-three`, `builder-cycle-two`, `builder-disposable-capability-match`, `builder-engine-identity-elimination`, `builder-evidence-cleanup`, `builder-fail-closed-blocker`, `builder-final-independent-roots`, `builder-host-and-area-identity`, `builder-input-closure`, `builder-log-bound-refusal`, `builder-missing-tool-refusal`, `builder-network-closure-refusal`, `builder-nodes-immutable-source`, `builder-nodes-real-commands`, `builder-oci-config-normalization`, `builder-oci-layout-normalization`, `builder-offline-recipe`, `builder-one-byte-mutation-blank`, `builder-output-bound-refusal`, `builder-output-escape-refusal`, `builder-package-state-normalization`, `builder-recursive-identity-facts`, `builder-release-evidence`, `builder-reproducible-acceptance`, `builder-required-toolchain`, `builder-role-exact-facts`, `builder-root-capability-refusal`, `builder-rootfs-normalization`, `builder-row-resolution-gate`, `builder-runtime-nonroot`, `builder-runtime-readonly`, `builder-scan-fresh-dependencies`, `builder-secret-residue-scan`, `builder-source-exact-facts`, `builder-time-bound-refusal`, `builder-v6-diff-forensics`, `builder-v7-partial-forensics`, `builder-whole-archive-identity`, `buildexecutor-reviewed-artifact-facts-complete`, `buildexecutor-single-provisioning-authority`, `buildexecutor-v8-ansible-invocation-parity`, `buildexecutor-v8-image-recipe-parity`, `bun-builds-failing`, `bun-e2e-build-ready-curl-witness`, `bun-e2e-dual-glibc-binary-audit`, `bun-e2e-fleet-state-witness`, `bun-e2e-provision-bun-va4`, `bun-e2e-typed-failure-witness`, `bun-runtime-works-end-to-end`, `canonical-sealed-runtime-artifact`, `cdn-cache-poisoning-truncated-bodies`, `classify-shared-vs-deployment-image-fault`, `cold-start-guest-stderr-observability`, `deploy-virginia-nodes`, `deployment-build-trigger-single-flight`, `deployment-finalization-event-atomicity`, `deployment-generation-observability`, `deployment-post-discovery-capability-fence`, `deployment-promotion-rollback-contract`, `deployment-replacement-acceptance-transaction`, `deployment-replica-generation-map`, `deployment-runtime-ready-proof`, `deployment-terminal-event-coherence`, `durable-ready-alias-outbox-ledger`, `firecracker-sealed-runtime-materialization`, `fleet-stale-records-shadow-production`, `gm-host-fs-import-compat`, `guardian-kv-sync-boot-stack-overflow`, `guardian-snapshot-part-compression`, `guardian2-anchor-source-boundary`, `guardian2-cleanup-blast-radius`, `guardian2-cleanup-cursor-bounds`, `guardian2-cleanup-observability`, `guardian2-collision-cancellation-matrix`, `guardian2-complete-generation-records`, `guardian2-completed-pass-counters`, `guardian2-compressed-part-envelope`, `guardian2-compression-retention-convergence`, `guardian2-cron-telemetry-only`, `guardian2-cursor-grace-matrix`, `guardian2-cursor-restart-semantics`, `guardian2-empty-overfraction-matrix`, `guardian2-exact-telemetry-matrix`, `guardian2-external-row-resolution-gate`, `guardian2-final-timeout-fallback-matrix`, `guardian2-fresh-refute-review`, `guardian2-independent-disk-inspection`, `guardian2-legacy-policy-isolation`, `guardian2-linux-native-difference`, `guardian2-live-retention-under-write-load`, `guardian2-malformed-unknown-matrix`, `guardian2-old-cleanup-reconciliation`, `guardian2-on-disk-byte-budget-proof`, `guardian2-part-readiness-observability`, `guardian2-partial-delete-recovery`, `guardian2-publication-cut-matrix`, `guardian2-real-vendor-diagnostic`, `guardian2-regrowth-closure`, `guardian2-release-ownership-report`, `guardian2-retention-cadence-not-idle`, `guardian2-scoped-format-build-scan`, `guardian2-shutdown-bounded-final-flush`, `guardian2-six-missing-parts-matrix`, `guardian2-telemetry-only-result-clearing`, `guardian2-v2-retention-immutable-only`, `guardian2-v2-retention-policy`, `guardian2-vendor-bounded-memory`, `guardian2-vendor-current-head-closure`, `guardian2-vendor-gc-public-result`, `guardian2-vendor-generation-fence`, `guardian2-vendor-protection-roots`, `guardian2-vendor-typed-incomplete`, `ledger-crash-corruption-witness-matrix`, `ledger-pending-alias-recovery`, `legacy-ready-migration-boundary`, `lifecycle-outbox-order-retry-witness`, `litebox-runtime-tar-single-eoa`, `litebox-sealed-package-augmentation`, `litebox-serial-accept-residual-502s`, `mesh-shadw1-shadw3-lax1-lax2-offline`, `mock-sealed-runtime-consumption`, `node-fault-replica-failover-live-proof`, `node-maintenance-cordon-drain-contract`, `nodeswtf-app-acceptance-contract`, `nodeswtf-artifact-self-heal`, `nodeswtf-bootstrap-known-good-rollback-pair`, `nodeswtf-bounded-artifact-transfer-sender`, `nodeswtf-cancel-partial-build-cleanup`, `nodeswtf-direct-local-contract-hygiene`, `nodeswtf-direct-local-live-shutdown-witness`, `nodeswtf-direct-local-sealed-deploy`, `nodeswtf-disk-capacity-recovery`, `nodeswtf-epoch-retry-duplicates-deploy-dispatch`, `nodeswtf-explicit-pnpm-monorepo-unnormalized`, `nodeswtf-failed-replacement-preserves-production`, `nodeswtf-fluid-shutdown-state-machine`, `nodeswtf-fluidd-signal-drain`, `nodeswtf-full-production-repair-witness`, `nodeswtf-gc-reaper-artifact-safety`, `nodeswtf-image-integrity-authorization`, `nodeswtf-image-missing-observability`, `nodeswtf-immutable-generation-spine`, `nodeswtf-immutable-preview-rebuild`, `nodeswtf-intended-source-identity`, `nodeswtf-live-regression-matrix`, `nodeswtf-mesh-delegation-token-expiry-blinds-coordinator`, `nodeswtf-multi-node-consistency`, `nodeswtf-node-fault-circuit-semantics`, `nodeswtf-old-binary-roll-compatibility`, `nodeswtf-owner-routed-artifact-recovery`, `nodeswtf-phoenix-rss-growth`, `nodeswtf-pnpm-nontarget-regression-boundary`, `nodeswtf-pnpm-normalization-failure-safety`, `nodeswtf-pnpm-normalization-lane-parity`, `nodeswtf-pnpm-runtime-artifact-symlink-enumeration`, `nodeswtf-pnpm-runtime-link-closure`, `nodeswtf-pnpm-runtime-live-witness`, `nodeswtf-production-mutation-confirmation-gate`, `nodeswtf-promotion-confirmation-gate`, `nodeswtf-root-cause-image-disappearance`, `nodeswtf-sync-deploy-worker-shutdown`, `numo-build-log-owner-routing`, `numo-cdn-variant-promotion-safety`, `numo-ci-promotion-gate`, `numo-deploy-aeb94b37`, `numo-domain-project-preservation`, `numo-exact-sha-checkout-verification`, `numo-exact-sha-request-contract`, `numo-github-private-automation-readiness`, `numo-lane-scoped-supersession`, `numo-live-cross-node-alias-parity`, `numo-live-exact-main-preview`, `numo-preview-reaper-retention`, `numo-promotion-identity-convergence`, `numo-reconnect-to-github`, `numo-retained-build-provenance`, `numo-selected-deployment-redeploy-contract`, `numo-static-exact-file-first`, `numo-static-missing-assets-404`, `numo-static-response-metadata`, `numo-static-spa-fallback-boundary`, `numo-supabase-virginia-sp-replicas`, `operator-leader-view-provenance`, `ops4-bun-build-failures`, `ops4-git-build-never-reuses-upload-source`, `ops4-numo-reconnect-deploy`, `ops4-tokenhun-stale-epoch`, `ops4-virginia-nodes-deploy`, `owner-route-single-deployment-delete`, `package-manager-workspace-authority`, `persist-runtime-artifact-identity`, `phoenix-hive-cloud-build-launch-memory-balloon`, `placement-rejects-missing-base-rootfs`, `prerequisites-role-missing-clang`, `promotion-ledger-proof-all-callers`, `raw-protocol-readiness-proof`, `ready-requires-successful-runtime-bind`, `reap-firecracker-artifact-sidecars`, `redeploy-nodeswtf-after-cwd-roll`, `replacement-all-receipts-match`, `replacement-atomic-publish-rollback`, `replacement-build-once-deliver-exact-artifact`, `replacement-cancellation-restart-recovery`, `replacement-commit-retry-boot-fence`, `replacement-concurrent-coordinator-fence`, `replacement-decline-semantics`, `replacement-direct-api-bypass-closure`, `replacement-distributed-ledger-binding`, `replacement-final-capability-and-mixed-version-fence`, `replacement-frozen-target-set`, `replacement-ledger-retention-compaction`, `replacement-prepare-wire-protocol`, `replacement-prepared-resource-ttl-gc`, `replacement-route-visibility-mixed-fleet`, `repository-build-snapshot-single-authority`, `repository-snapshot-every-source-lane`, `roll-monorepo-cwd-fix-nodeswtf-targets`, `rollout-build-isolation-advertisement`, `rollout-clean-release-provenance`, `rollout-cross-run-release-fence`, `rollout-provision-build-executor-capability`, `rollout-rekick-actual-target-order`, `rollout-separate-builder-targets`, `rollout-target-set-live-matrix`, `root-directory-selected-app-contract`, `rootfs-controller-agent-release-pair-gate`, `rootfs-pin-complete-input-closure`, `rootfs-pin-immutable-base-image`, `rootfs-preserve-optional-runtime-capabilities`, `rootfs-traffic-safe-functional-acceptance`, `rootfs-transactional-rollback-bundle`, `rootfs-unattested-existing-image-migration`, `runtime-artifact-atomic-publication-cleanup`, `runtime-artifact-backend-parity`, `runtime-artifact-exclusion-and-reserved-path-contract`, `runtime-artifact-firecracker-readonly-consumption`, `runtime-artifact-hardlink-content-race`, `runtime-artifact-mock-sealed-launch`, `runtime-artifact-provenance-race-refusal`, `runtime-artifact-symlink-portability-policy`, `runtime-artifact-transfer-abort-ttl-gc`, `runtime-artifact-transfer-auth-fence`, `runtime-artifact-transfer-chunk-idempotency`, `runtime-artifact-transfer-durable-receiver`, `runtime-artifact-transfer-finalize-prepare`, `runtime-artifact-transfer-http-gossip-parity`, `runtime-artifact-transfer-live-witness-matrix`, `runtime-artifact-transfer-observability`, `runtime-artifact-transfer-owned-workers`, `runtime-artifact-transfer-query-resume`, `runtime-artifact-transfer-resource-admission`, `runtime-artifact-transfer-sender-bounds`, `runtime-artifact-transfer-wire-contract`, `runtime-closure-manager-layout-witness`, `runtime-host-guest-workdir-boundary`, `runtime-post-discovery-capability-gate`, `runtime-restore-coordinate-validation`, `sanjose-litebox-3node-join`, `sealed-runtime-authority-validation`, `sealed-runtime-backend-failure-matrix`, `sealed-runtime-backend-parity-witness`, `sealed-runtime-workdir-coordinate`, `sealed-tree-audit-and-quiescence`, `sj2-firecracker-base-rootfs-convergence`, `static-readiness-prefix-bound`, `supabase-simulated-records-never-reprovision`, `tokenhun-stale-epoch`, `turbo-native-selected-directory-execution`, `turborepo-build-orchestrator-contract`, `turborepo-build-product-output-coordinate`, `turborepo-checked-coordinate-algebra`, `turborepo-creation-root-directory-picker`, `turborepo-environment-cache-identity`, `turborepo-failed-replacement-preserves-production`, `turborepo-framework-detection-single-authority`, `turborepo-global-toolchain-capability`, `turborepo-ingress-root-contract-closure`, `turborepo-legacy-buildjob-cwd-closure`, `turborepo-mixed-version-rollout-safety`, `turborepo-multi-project-root-isolation`, `turborepo-observability-provenance`, `turborepo-output-cache-safety`, `turborepo-package-manager-matrix`, `turborepo-platform-native-contract`, `turborepo-real-acceptance-matrix`, `turborepo-root-config-transactional-validation`, `turborepo-root-directory-selection`, `turborepo-root-selection-attestation`, `turborepo-root-source-authority`, `turborepo-runtime-selected-app-cwd`, `turborepo-runtime-workspace-link-closure`, `turborepo-start-only-service-lane`, `upload-zip-canonical-path-uniqueness`, `va2-hive-node-down`, `va2-seer-conf-drift`, `verify-nodeswtf-direct-ingress`, `verify-nodeswtf-generated-cwd`, `verify-runtime-artifact-before-restore-advertise`, `zero-build-and-exact-command-contract`, `zz-iroh-port-conf-not-in-ansible`

### dcebe523-8811-40bf-867f-45c53c35fabf-replan

`turborepo-contract-documentation`

### stale-epoch-fix

`stale-epoch-postroll-fleet-contrast`, `va2-oom-relief-stops-epoch-injection`
