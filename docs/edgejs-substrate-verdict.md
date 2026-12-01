# Edge.js (edgejs.org) as a universal primary runtime: verdict

Status: **VERDICT ISSUED**. Research and live execution only. No code change, no roll,
no push, no deploy, no DNS write, no persistent host edit. Evidence bundle
`id=edgejs-substrate-research-20261201`, `sha256=982a1cd409c24fd08162f368a1ed6d2bddfab6134c20e5bf569fa812e0161b80`,
`utc=2026-12-01T02:51:18Z`. Adversarial workflow `wf_47295632-730` (partial: see section 6).

The question: is Edge.js a viable substrate and PRIMARY runtime for our
Node.js/Bun/other apps, universal across EVERY app or workload a tenant might
deploy, where the tenant must NOT reconfigure or recompile their app, and we
would take any arbitrary deployment and make it run in the Edge.js WASM sandbox?

## 1. Verdict: NO. It cannot be the universal primary runtime, and the WASM path cannot take an arbitrary unchanged app.

It is a real and interesting project, and there is a narrow role for it (section
5). But the requirement as stated has three independent hard failures, each
witnessed by live execution or by the project's own source:

1. **Not a universal substrate.** It is a JavaScript/Node-API runtime. Our
   platform's runtime contract has six co-equal classes (`Runtime::Node`, `Bun`,
   `Python`, `Container`, `Wasmer`, `Command`) in
   `crates/hive-core/src/proto.rs:145-192`. Python stdlib HTTP servers
   (`examples/hello/server.py`), OCI/microVM workloads
   (`examples/minecraft-server/compose.yaml`), native Rust ELF binaries on
   `$PORT` (`docs/rust-functions.md`), and real WASIX `.wasm` modules cannot be
   served by a Node-API JS-WASM runtime at all. A "primary runtime for every
   workload" is a category error here.

2. **Zero-reconfiguration is false in the WASM sandbox.** The site's headline is
   "Every npm package. Every Node.js API. Zero rewrites", but the WebAssembly
   sandbox is opt-in via `--safe`, and running an app there needs a WEBc package,
   volume mounts, an env allowlist, guest path rewriting and a symlinked
   `node_modules/.bin/node` (`scripts/edge-wasix-framework-runner.sh:74-169`).
   Live: in the WASM guest `process.env.PORT` is `undefined` and `cwd=/home`,
   while native `edge` sees `PORT=4311` and the real cwd. An arbitrary app whose
   start command is `node server.js` and reads `$PORT` silently gets the wrong
   port. That is reconfiguration of every deployment.

3. **The app-compatibility surface is smaller than "every app", in exactly the
   places our apps live.** Bun APIs are absent (live, unchanged
   `examples/bun-basic-api/server.js` -> `ReferenceError: Bun is not defined`);
   our examples use `Bun.serve`, `Bun.sleep`, `Bun.version`,
   `process.versions.bun`. Native `.node` addons are impossible in the WASM
   guest (live -> `ERR_DLOPEN_FAILED | dlfcn unsupported on WASIX`); upstream
   issue #113 disables `process.dlopen` on the NATIVE binary too for WASIX
   parity, specifically naming bcrypt and sqlite3. Our own UI depends on
   `sharp`, `@next/swc`, `@cbor-extract`, `@unrs/resolver-binding` and
   `fsevents` `.node` binaries. `crates/hive-cloud/src/browser_artifacts.rs:88-110`
   already records this exact class as unimplementable in a non-native substrate.

## 2. What Edge.js actually is (measured)

- `https://www.edgejs.org/` -> 200, 1700-byte SPA shell; title "Edge.js - Run
  Node.js safely, anywhere, with any JS engine". Marketing bundle at
  `/assets/index-DoJziSgU.js` (408826 bytes).
- Upstream `github.com/wasmerio/edgejs` (Wasmer), MIT, created 2026-03-01,
  pushed 2026-11-21, 853 stars, 33 open issues, **0 GitHub releases**.
  `VERSION.txt` = 0.2.5; `wasmer.toml` package version 0.1.24.
- Architecture: a Node-compatible runtime built around N-API as the boundary,
  ported from Node source, with V8 / JavaScriptCore / QuickJS engine adapters
  (`ARCHITECTURE.md`). Non-goal, stated verbatim: "Full Node parity in one step."
- Roadmap issue #8: "0.x - Production Readiness" is still the current milestone;
  its targets include "Fully Audited security" and "Used in production
  successfully by at least one Edge/hosting provider without any unresolved
  issues". The site says "currently in alpha (0.x)", "production-ready with the
  1.0 release", and "no compatibility claim is ever absolute".
- Nightlies only, in `wasmerio/edgejs-nightlies` and `wasmerio/ubi-nightlies`,
  latest published 2026-10-03 (repo kept moving to 2026-11-21). Assets:
  `edge-darwin-arm64.zip`, `edge-linux-amd64.zip`, `edge-wasix.zip`, plus
  QuickJS variants.

## 3. Live execution witnesses (local, bounded, no production contact)

Toolchain on this host: `edge` 0.2.5-v8-nightly (`v24.13.2-pre`,
`process.versions.edge=0.2.5-g57af363`), `wasmer 7.2.1`, `bun` present,
`node v24.15.0`. Archive unpacked into its own fresh directory, probes written
to a separate directory and passed by absolute path.

| probe | result |
| --- | --- |
| `edge --version` | `v24.13.2-pre` |
| `edge -p process.versions` | node 24.13.2, v8 15.9, napi 10, icu 78.2 |
| unchanged `examples/bun-basic-api/server.js` under `edge` | `ReferenceError: Bun is not defined` |
| `typeof Bun` under native `edge` AND WASM `--safe` | `undefined` in both |
| `require("sharp")` under native `edge` (NODE_PATH to `ui/node_modules`) | loads, `sharp.versions.vips=8.18.6` |
| `process.dlopen(m, <real @cbor-extract .node>)` native `edge` | `ERR_DLOPEN_FAILED` (mach-o slice mismatch on wrong-ABI binary) |
| same `process.dlopen` in WASM `--safe` | `ERR_DLOPEN_FAILED \| dlfcn unsupported on WASIX` |
| `edge --safe` default | `Unable to find "wasmer/edgejs@=0.2.5-g57af363" in the registry` (open issue #167: binary pins `wasmer/edgejs`, nightly publishes `syrusakbary/edgejs`) |
| `EDGE_WASMER_PACKAGE=wasmer/edgejs@=0.2.5 edge --safe` | `Spawn failed ... unknown import "napi_extension_wasmer_v0"."unofficial_napi_configure_runtime"` |
| `EDGE_WASMER_PACKAGE=wasmer/edgejs-quickjs@=0.2.5 edge --safe -e ...` | **WASM sandbox does boot and run JS**; `WASM_OK object 24.13.2 undefined function` |
| WASM guest with `PORT=4311` set on host | `PORT=undefined`, `cwd=/home`, `env_canary=undefined` (host env does not cross) |
| WASM guest `http.createServer().listen(0)` | `LISTEN=ok` (a socket can bind, with the right capability grants) |
| WASM guest loading a host script by absolute path | `Cannot find module '/private/tmp/.../plain.js'` (no implicit mount) |

The `--safe` default failure is a packaging defect (wrong registry namespace),
not proof the WASM path is nonexistent: with the published QuickJS package it
boots. That makes the verdict sharper: WASM execution works, but an arbitrary
app does not cross into it unchanged.

## 4. Upstream gaps that bear directly on "any arbitrary app"

- Issue #113 (closed): "WASIX cannot load native addons, so the native binaries
  now refuse them too: `process.dlopen` throws a catchable
  `ERR_DLOPEN_FAILED`". Issue #111: "SQLite was resolved as no-go".
- Issue #75 (open): "Track skipped Node compatibility tests from CI
  stabilization" - HTTP/2, TLS lifecycle, domain abort, keep-alive, hanging
  abort tests. The Makefile declares 13 named `WASIX_SKIP_*` groups and 147
  distinct skipped Node test names, and CI sets `FRAMEWORK_TEST_SKIP_SAFE=1`
  for framework lanes. The site's "passes 100% of the official Node.js
  reference test suite" is therefore a statement about a gated subset, not
  the full suite in the WASM lane.
- Open WASIX correctness issues: #166 stdout/stdin are no-op streams when
  piped (breaks `execSync`, `spawnSync`, npm scripts, agents); #115
  cluster/fork IPC and reuseport scheduling; #181-188 Worker lifecycle,
  `cpuUsage`, `RequestInterrupt`, `structuredClone`/`postMessage`; #184
  `fs.open` numeric flags; #189 `NODE_COMPILE_CACHE` stubbed; #190-191 error
  formatting differs from Node. #118 is an open framework matrix over
  DB-backed apps.
- `SECURITY-HOST-JS-NAPI.md`: host-JavaScript N-API mode "is not a security
  boundary"; hardening is deferred; the doc lists realm escapes, ambient
  host authority, cross-worker handle guessing, unbounded host-memory
  retention and 128 MiB per-socket buffers, and says "Until then, use the
  embedded-engine package for workloads that rely on a JavaScript engine
  sandbox". The root `wasmer.toml` publishes exactly that engine-free,
  host-provided-N-API package.
- `ARCHITECTURE.md` non-goals: "Full Node parity in one step", "Immediate
  support for every Node CLI/runtime flag".

## 5. Where it IS interesting (a narrow, opt-in role, not primary)

- As a **secondary, opt-in runtime** for a reviewed subset: pure-JS Node apps
  with no native addons, no Bun globals, no piped-stdio subprocess pattern,
  no cluster/worker dependence, and with a compatibility matrix we own. Its
  WASM sandbox could be a useful isolation primitive for untrusted or
  AI-generated code once 1.0 lands and the security doc's exit criteria are met.
- As a **drop-in `node` CLI** for our build/lane tooling (native mode, not the
  WASM sandbox) - the `edge npm install` wrapping is genuinely ergonomic. This
  is a build-tool experiment, not a serving substrate.
- Worth re-evaluating at 1.0, after the roadmap's "Fully Audited security" and
  "used in production successfully by at least one provider" targets are met,
  a compatibility matrix exists across OUR workload classes, and native addon
  parity has a real answer.

## 6. Integration cost and axioms (why "just make it primary" is not a small change)

- `crates/hive-core/src/proto.rs:179-200` infers runtime from arbitrary
  `start_cmd` (`bun`, `node`, `npm`, `python3`, `__container__`, raw binary).
  Making a WASM-wrapped JS engine primary would require a new Runtime variant,
  a new capability bit, and changes to every producer/consumer of
  `Runtime::resolve` - a roll, needing the operator's word.
- `crates/hive-cloud/src/resources.rs:29-45,125-165`: "Capability is PROBED and
  ADVERTISED, never assumed". `wasm_runtime` / `bun_runtime` are `Option<bool>`
  where `None` = NOT CAPABLE; Litebox reports `wasm_runtime` from
  `which("wasmer")` and `bun_runtime = Some(false)` unconditionally.
- `crates/hive-cloud/src/schedule.rs:128-140`: `wasm_capable` / `bun_capable`
  gate placement. `crates/hive-backend/src/mock.rs:510-530` refuses a
  `runtime="wasmer"` deployment when the CLI is not on PATH.
- Every backend calls `env_clear()` (`litebox.rs:2393`, `mock.rs:542`,
  `firecracker.rs:2724`, `hive-cell-agent/src/main.rs:661`). AGENTS.md: tenant
  processes get their env from nothing, because the node env holds
  `HIVE_SECRET_KEY`, `HIVE_JWT_SECRET`, `HIVE_INTERNAL_TOKEN`. The WASM runner's
  env allowlist is a different contract; an arbitrary app that inherits the
  wrong env is both a functional and a security defect.
- AGENTS.md: Litebox is NOT Firecracker/gVisor isolation (guest and enforcement
  share one address space; seccomp-bpf is only a backstop). Adopting a new
  sandbox as the primary isolation boundary is a security decision, not a
  runtime swap.
- The site's own FAQ says Edge.js "does not rely on traditional containers or
  hardware virtualization for sandboxing". Our axiom set does not permit
  swapping a capability-probed, isolation-backed cell path for a JS-engine
  sandbox that its own security doc calls "not a security boundary".

## 7. Adversarial verification

Bounded low-effort workflow `wf_47295632-730` (3 lenses + 2 refuters). Two
lenses returned, both `supports_viable=false` with high confidence:
`workload-classes` gave 11 file:line-anchored evidence items and 6 blockers,
and `integration-axioms` gave 11 evidence items and 9 blockers. The first
independently names the six runtime classes, native addons, Bun globals, the
skipped-test and `FRAMEWORK_TEST_SKIP_SAFE` gaps, and the WASIX stdio/cluster/
worker issues. The second names the new probed capability bit / Runtime variant
/ placement predicate / contract-binding / runtime-artifact / build-isolation
work a primary switch would require, warns that aliasing `--safe` onto an
existing Runtime variant would weaken gates, and cites
`docs/laboon-substrate.md:140-152,159-210` where this repo already records the
integration price of a new primary substrate. Both lenses were read-only and did
not re-run the `edge` binary themselves; the live witnesses in section 3 are
this run's own. The third lens and both refuters had not returned when this
verdict was committed, so **no synthesis verdict is claimed**; the verdict above
stands on the live witnesses and upstream source quoted here, not on the swarm.

No test files were written. No push, no roll, no DNS write, no persistent host
edit, no tenant state mutation. Local commit only.
