# ARM relay-only shadow node bring-up, 2026-12-01

Live witnesses against `ubuntu@100.93.155.107` (Tailscale CGNAT), using
`~/.ssh/bill/bill`. No secret, env value, key or token is printed or stored
anywhere in this record.

## Host facts (measured, not assumed)

| fact | value |
| --- | --- |
| arch / OS | `Linux 6.8.0-147-generic aarch64`, Ubuntu 24.04 |
| cores / RAM / disk | 8 / 11 GiB / 77 GiB (73 GiB free after bootstrap) |
| `/dev/net/tun` | present (Litebox per-cell TUN networking) |
| `/dev/kvm` | absent (Firecracker/PVM roles cannot apply) |
| GPU | none: no `/dev/dri`, no `/dev/nvidia*`, no `nvidia-smi`, `/sys/class/drm` has only `version` |
| Tailscale self | `100.93.155.107 shadw-node shadw-node.<tailnet>.ts.net linux -` |
| SSH / sudo | `ubuntu@`, `sudo -n` works |
| pre-existing hive service | none |

## What was built on the host

| artifact | witness |
| --- | --- |
| `hive-cloud` | native aarch64 release, `Finished in 11m 58s`, rc=0, 151,864,656 bytes, `file` = `ELF 64-bit LSB pie executable, ARM aarch64 ... not stripped` |
| `hive-cell-agent` | static relink rc=0, 3,197,368 bytes, no PT_INTERP |
| Litebox pinned sha | `git fetch origin c325d5d9d446948b2b9030a3589bbee482b58c88` then checkout; a plain `git clone` + checkout fails with `reference is not a tree` (history was rewritten twice) |
| three fleet patches | `PATCH_OK=networking`, `fork-inplace`, `tcp-keepalive` |
| Litebox runner | aarch64 release rc=0, 16,970,320 bytes, staged at `/usr/local/bin/litebox-runner` |
| Node 24 | aarch64 official tarball, SHA-256 verified against `SHASUMS256.txt`, `v24.22.3` |
| build-artifact cleanup | 8,521 MiB -> 5,439 MiB used; retained both binaries + runner; guard refused on empty keep-set or live cargo |

## Decisive blocker: Litebox on aarch64 is NOT verified

`hive-cloud --litebox-probe` exits FAIL:

```
litebox smoke test: FAIL - litebox rewriter smoke test exited non-zero
(exit status: 127); stderr: /usr/bin/echo: error while loading shared
libraries: libc.so.6: failed to map segment from shared object
```

This matches `ansible/roles/litebox/files/PATCHES.md:431` ("aarch64 branches
are unbuilt"). The x86_64-only `check_trampoline_magic` in
`litebox_shim_linux/src/syscalls/mm.rs` and the missing aarch64 ELF mapping
path are upstream work, not a config problem. A bounded first-party patch
(`aarch64-signalfd.patch`) makes the runner COMPILE on aarch64 (the
x86_64-only `Sysno::signalfd` arm was unguarded) but does not make it WORK.
`HIVE_LITEBOX_VERIFIED` therefore stays UNSET. No tenant workload may be
placed on this node until a real probe PASS on this host: without it Linux
falls back to MockBackend, which runs tenant commands on the HOST shell.

## The four additions, with their real gates

| addition | decision |
| --- | --- |
| BUILD_ISOLATION executor as a capability | `NodeInfo::build_isolation_protocol` is a boot probe (`build_executor::init_installed()` reading `/var/lib/hive/build-executor.json`), never a hand-set flag. The sanctioned roll pins gVisor `build_executor_gvisor_arch == "x86_64"` (`00-preflight.yml:38`) and needs a NEW reviewed digest-pinned aarch64 base. Never invent a digest. Until then the node correctly advertises `None` and is excluded from repository-build placement. |
| Databases schedulable + resolvable here | `databases::db_host_admissible` requires `public_ip` or `public_ip6`; a relay-only node has neither, so NEW placement is refused to avoid a STRANDED database (the `<slug>.{db_domain}` record has no address to publish and `db_gateway` splices on that SAME node). Seer delegates only names with >= TWO proven nameservers, so a one-node region cannot get delegation. A tailnet-resolvable `HIVE_PUBLIC_IP6` plus a DB-zone answer for it is the precondition. Never re-host a stranded database: re-provisioning yields an EMPTY one. |
| Clean up compile/build artifacts | Done on the host, with a blast-radius guard (empty keep-set / live cargo refuse). The reusable `--clean-artifacts` path in `scripts/build-arm-fleet-binary.sh` keeps installed binaries and reclaims only Cargo intermediates. |
| GPU inference deployable as a project | No GPU is exposed, so `detect_gpus()` returns `(0, None, 0)`, `gpu_count=0`, and GPU functions are refused with "no serverless GPU". Do NOT fake one with `HIVE_GPUS`. Inference IS already deployable as a PROJECT: a project's inference spec gets `HIVE_INFERENCE_URL` injected into its env (`crates/hive-cloud/src/inference.rs`, `docs/inference-backends.md`), calling the fleet's managed endpoint without a local GPU. If a GPU is later passed through, boot probes it with no config change. |

## Relay-only / ingress contract

- No `hive_public_ip`, `hive_ingress_enabled=false`: never published to DNS.
- `HIVE_RELAY_URLS` = https `:3343` HOSTNAMES (wildcard cert
  `*.relay.shadw.app`); an IP-literal URL fails TLS verification.
- `HIVE_BOOTSTRAP_PEERS` = ADDRESSED peers
  `<64hex>[@ip:port[+ip:port]][|relay-url]`, never bare ids.
- `HIVE_DHT_PUBLISH_DIRECT=0`: publish the relay URL only.
- `HIVE_PRIVATE_ADDR` + `HIVE_IROH_PORT`: Tailscale CGNAT address.
- `HIVE_TRUSTED_NODE_IDS` + `HIVE_PEER_TRUST=1`: every fleet id, else
  `REJECTED mutating gossip: no verified+trusted signer`.
- `scripts/hive-lockdown.sh` is the sole firewall; PEERS/PRIVATE_PEERS are
  generated by `scripts/gen-hive-lockdown.sh`; the Tailscale accept goes in
  the hook-input BASE chain, not a priority -95 side table.
- Verify ports from a FLEET vantage, never the laptop, and serve a URL from
  the node to itself first.

## Files

- `scripts/build-arm-fleet-binary.sh` - native aarch64 lane + ELF/.symtab/
  static-agent assertions + bounded cleanup.
- `ansible/roles/litebox/files/aarch64-signalfd.patch` - first-party aarch64
  BUILD fix (not a workaround for the failed probe).
- `ansible/playbooks/node-join-arm-relay.yml` - day-2 bring-up with all gates
  FAIL CLOSED.
- `ansible/inventory/group_vars/arm_relay.yml` - relay-only defaults.

## Pending validation (before any push or roll)

| file | witness |
| --- | --- |
| `scripts/build-arm-fleet-binary.sh` | `bash -n` PASS; embedded ELF checker logic PASS; run end-to-end on a clean aarch64 host and read `ARM_BUILD_DONE` |
| `ansible/roles/litebox/files/aarch64-signalfd.patch` | `git apply --check` against pristine pinned tree PASS; full runner rebuild rc=0; `--litebox-probe` still FAIL (expected) |
| `ansible/playbooks/node-join-arm-relay.yml` | `ansible-playbook --syntax-check` rc=0, 6 plays; YAML parse PASS |
| Litebox verification | `hive-cloud --litebox-probe` must return PASS on this host before `HIVE_LITEBOX_VERIFIED=1` |
| BuildExecutor | NEW reviewed aarch64 digest-pinned base, then `BUILD_ISOLATION_UNAVAILABLE` clears |
| Databases | proven public/tailnet-resolvable address + DB-zone answer, then `db_host_admissible` admits |
| Ports | verify from a FLEET vantage and self-serve a URL from the node |

`git diff --check` clean. No test files. No push, no roll, no DNS write, no
tenant state mutation.

## Operator input still required (never committed)

`ansible/inventory/hosts.ini` is operator-owned and git-ignored; these lines are
NOT part of the commit. A relay-only node needs its own group under
`[platform:children]` (so `HIVE_NODE_ROSTER` and `hive_expected_node_ids` see
it) but must never be named in `[glibc239]`/`[glibc238]` (those groups elect the
x86_64 cross-build host). Add, with real values:

```
[platform:children]
fc_kvm
fc_pvm
arm_relay

[arm_relay]
fc-shadow-arm ansible_host=<tailscale-cgnat-ip> ansible_user=ubuntu \
  hive_name=fc-shadow-arm hive_region=<new-region> \
  hive_private_ip=<tailscale-cgnat-ip> hive_iroh_port=3399 \
  hive_relay_urls=https://fc-phoenix.relay.shadw.app:3343,https://fc-sanjose.relay.shadw.app:3343,https://fc-virginia.relay.shadw.app:3343 \
  hive_bootstrap_peers=<64hex>@<ip:port>|https://<relay>.relay.shadw.app:3343 \
  hive_trusted_node_ids=<comma-separated 64hex fleet ids INCLUDING this node> \
  hive_ingress_enabled=false
```

No `hive_public_ip`: the node is never published to DNS. Run
`scripts/gen-hive-lockdown.sh` afterward so PEERS/PRIVATE_PEERS pick up the
private address, then `ansible-playbook playbooks/node-join-arm-relay.yml -e
new_node=fc-shadow-arm`. Verify ports from a FLEET vantage, not this laptop,
and serve a URL from the node to itself first.

The playbook deliberately stops at the `--litebox-probe` assert today. It is
intentionally NOT started as a service: on Linux an unverified Litebox falls
back to MockBackend, whose tenant commands run on the HOST shell. That is a
security gate, not a warning, and it needs a real aarch64 Litebox fix plus the
operator's one-way-door decision before this node may serve anything.

## CI gates actually run (2026-12-01)

| gate | result |
| --- | --- |
| `python3 -I scripts/check-contract-bindings.py --check` | PASS bindings=34 layers=4 gates=35 fail_open=4 secrets_clean=1 |
| `sh scripts/cli-acceptance.sh` | 35 passed / 0 failed (rc=0) |
| `cargo test --workspace --locked`, first run | 1 FAILED in `fluid-gateway/tests/gateway.rs`: `wait_until_lease_held_open_after_response_for_a_bun_function`, 404 vs 200; 11 passed |
| same test run alone | PASS (1 passed, 0 failed) |
| full `fluid-gateway --test gateway` binary rerun | 12 passed / 0 failed |
| `cargo test --workspace --locked`, rerun | rc=0, all pass |
| `git diff --check` | clean |
| `ansible-playbook --syntax-check` | rc=0, 6 plays |
| `bash -n scripts/build-arm-fleet-binary.sh` | PASS |
| `git apply --check` of aarch64-signalfd.patch vs pristine pinned tree | PASS |

The one failing test is a concurrency flake, not a regression: this session's
diff contains no Rust source (shell, ansible, YAML, docs, and one patch only),
and the test passes both alone and with its full binary on rerun. No test file
was written or edited. `scripts/cli-acceptance.sh` prints benign `rm` warnings
while cleaning its scratch dir (read-only staged artifacts); the script's own
result line is `35 passed, 0 failed` and rc=0.

Attribution: dywongcloud only, no Co-Authored-By or Claude/Anthropic trailer.
No push.
