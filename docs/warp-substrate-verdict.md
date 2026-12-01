# warp (github.com/samyfodil/warp) for arbitrary Node.js / native gyp / Next.js: verdict

Status: **VERDICT ISSUED**. Research and bounded local live execution only. No code
change, no roll, no push, no deploy, no DNS write, no persistent host edit, no
tenant state mutation. Evidence bundle `id=warp-substrate-research-20261201`,
`sha256=8cbf70b816ed8a63a22edf5b054cb12cb900202dd36f330dcaa4ea6a0634e12a`,
`utc=2026-12-01T03:43:29Z`. Adversarial workflow `wf_06008d58-43d` (partial:
see section 7).

Question: can ARBITRARY Node.js apps, including native node-gyp `.node` addons
and Next.js apps, run in warp, with no app reconfiguration or recompilation?

## 1. Verdict

| Claim | Answer |
| --- | --- |
| Arbitrary Node.js apps, unchanged | **NO.** A substantial Node.js compatibility layer exists and plain JS runs well, but it is a subset, not Node.js. |
| Native node-gyp / `.node` / N-API addons | **NO, categorically and by design.** Warp runs no native code; `process.dlopen` always throws. |
| Next.js | **QUALIFIED YES, but not arbitrary and not unchanged.** Only a specifically rebuilt Next.js standalone *production* server, with a rewritten `package.json` start script, dependencies pre-installed by real npm, and no native addon anywhere in the module graph. |
| Bun APIs | **NO.** `Bun` is undefined. |

The short answer to "we would take any arbitrary app/deployment and make it run":
warp is a serious and unusually coherent engine with a real security model, but
native addons are a hard wall, and Next.js needs a purpose-built archive. It is a
candidate for a narrow, opt-in lane, not a drop-in primary runtime.

## 2. What warp is (measured)

- `github.com/samyfodil/warp`, "Secure JavaScript and Python for the AI era".
  Apache-2.0, created 2026-11-30, pushed 2026-11-30, **1 star, 1 fork,
  0 issues, 0 releases, 0 tags, 24 commits**, README: "under active development",
  "APIs may still change before 1.0".
- A from-scratch pure-Go engine: JavaScript and Python 3.12 compile to one
  register bytecode, run on an interpreter or linked amd64/arm64 machine code,
  in one capped arena with a precise non-moving collector. No cgo, no LLVM, no
  V8, no CPython binary. "No ambient authority": a program reaches files,
  sockets, processes and env only through a host interface the embedder grants.
- `js/` and `python/` are Go embedding APIs; `nodejs/` (644 non-testdata files)
  is a Go-implemented Node.js compatibility layer; `cmd/warp` is the CLI.
- Language conformance: `docs/PARITY_REPORT.md` reports 50,564 / 50,606 test262
  files passing (99.9%), 0 "Node passes, warp fails". This measures **JS language
  and built-ins**, NOT Node.js core-module or npm API compatibility. The README
  says so itself: "A module being present does not mean it matches Node.js's API
  completely."

## 3. Live execution witnesses (local, bounded, isolated)

Built from a fresh source tarball in its own directory with Go 1.26.1 +
GOTOOLCHAIN=auto (module asks for Go 1.27) into a 93,367,554-byte static binary
at `/private/tmp/warp-src-20261201/warp-bin`. CGO_ENABLED=0. Probes were written
to a separate directory and passed by absolute path.

| probe | result |
| --- | --- |
| `warp -e 'const a=[1,2,3].map(x=>x*2); a.join(",")'` | `2,4,6` |
| `warp node plain.js` | `NODE=v23.11.1 BUN=undefined dlopen=function fs=function` |
| plain `node:http` server on `$PORT`, curl | **HTTP 200**; `fs.readFileSync` reads 858 bytes; `net.createServer().listen(0)` binds; `PORT` and cwd pass through |
| `require("sharp")` from `ui/node_modules` | `Could not load the "sharp" module ... ERR_DLOPEN_FAILED: @img/sharp-darwin-arm64/lib/sharp-darwin-arm64-0.35.4.node: warp cannot load native addons` |
| `process.dlopen(m, <real @cbor-extract .node>)` | `ERR_DLOPEN_FAILED \| ...: warp cannot load native addons` |
| `warp node examples/bun-basic-api/server.js` (unchanged) | `ReferenceError: Bun is not defined` |
| `warp build` with `start: "next start"` | `warp build: package.json's start script "next start": it does not run a file with node` |
| `warp build -skip-build` with a `.node` in the module graph | **exit 2, no archive**: `.../binding.node is a native addon, which warp cannot run` |
| control: same project, `.node` replaced by a JS module | **exit 0, archive written** (`2 modules, 2 resources`) |
| `require("next")` under `warp node` with our `ui/node_modules` | `REQ_OK` |
| `require("next/dist/server/next-server")` | `ERR_UNKNOWN_BUILTIN_MODULE: No such built-in module: node:inspector` |
| 42 probed `node:` builtins | **34 load**; **8 missing**: `http2`, `inspector`, `wasi`, `sqlite`, `test`, `trace_events`, `repl`, `sys` |

## 4. Native addons: a hard wall, stated by upstream itself

- `nodejs/process/methods.go:138-170`: "Warp runs no native code ... then the
  load fails", and `process.dlopen` unconditionally throws
  `ERR_DLOPEN_FAILED` with `filename + ": warp cannot load native addons"`.
- `nodejs/require/resolve.go:277-288`: `findAsFile` probes only `path`,
  `path + ".js"`, `path + ".json"`. `findIndex` probes only `index.js`,
  `index.json`. There is no `.node` load path.
- `cmd/warp/build.go:163,384-385,547-549`: native addons are "left out ...
  which warp cannot load"; an entry that is a `.node` returns
  `"is a native addon, which warp cannot run"`.
- `docs/61-warp-archive.md:115-116,167`: "A native addon (`.node`, or a CPython
  extension module) cannot run on warp, so the build refuses a package that
  needs one and names it".
- Exhaustive `gm.codesearch` over the 4,612-file source tree found **0**
  occurrences of `better-sqlite3`, `node-gyp-build`, `require("bindings")` or
  `require('bindings')`, and no Go port of any native npm module. `bcrypt` hits
  are crypto algorithm names; `sqlite3` hits are Python's stdlib; `sharp` hits
  are English prose ("sharp edge"). So there is no shim that would let a native
  package work anyway.
- Consequence for us: our UI depends on 6 real `.node` binaries (`sharp`,
  `@next/swc`, `@cbor-extract`, `@unrs/resolver-binding`, `fsevents`). Any of
  them in the runtime graph fails. `crates/hive-cloud/src/browser_artifacts.rs:88-110`
  already records native addons as unimplementable in a non-native substrate.

## 5. Next.js: what actually works, and what "arbitrary" would require

Upstream's claim is real but narrow: README:173 "It runs a Next.js production
server", and docs/67, 74, 77, 79 benchmark a Next.js SSR server (docs/74: warp
426 req/s at 2,363 us CPU/request vs node 1,672 req/s at ~680 us, i.e. ~3.9x
slower on that workload). The conditions are in `docs/61-warp-archive.md:140-171`:

- The project's `build` script must be a real `next build` producing
  **standalone output plus copied public/static**, e.g.
  `next build && cp -r public .next/standalone/ && cp -r .next/static .next/standalone/.next/`.
  `warp build` runs that script with the real npm/pnpm/yarn/bun on the host
  (`cmd/warp/build.go:209-219` shells out to `<pm> run build`), so warp itself
  does not build Next.js.
- The `start` script must be rewritten to `node .next/standalone/server.js`.
  **`next start` is an error** (witnessed above). `next dev` has no equivalent.
- Dependencies must already be installed; "The build installs nothing".
- Every module the entry reaches is compiled into a `.warp` archive; native
  addons are refused; a sealed archive (the default) fails any module request
  leaving it; computed `require`/`import()` needs `-include <glob>` or the
  build names it as unresolved. Bundler output (Vite/esbuild/Rollup/tsup) is
  the "usual input" (docs/61:173-181), i.e. plain lowered JS, not TS/JSX source.
- Live: our actual Next.js 16.3.3 app has `.next/BUILD_ID` but **no
  `.next/standalone/server.js`** (`next.config.mjs` has no standalone output),
  and `next/dist/server/next-server` fails on warp's missing `node:inspector`
  builtin. So our app, unchanged, does not run under warp.
- Independently verified from the npm registry: `next@16.4.6` declares **9
  optional native dependencies** - the eight platform `@next/swc-*` packages
  and `sharp@^0.35.5` - and `@next/swc-darwin-arm64@16.4.6` has
  `main: next-swc.darwin-arm64.node`, i.e. a `.node` binary as the package
  entry. Any of these reaching the runtime graph is refused by warp. Next.js
  image optimization (`sharp`) and SWC-driven paths are therefore not portable
  without removing or replacing them.

That is precisely the reconfiguration the requirement forbids. Next.js support
is a **curated build recipe**, not arbitrary compatibility.

## 6. Integration with this platform

- Our runtime contract has six co-equal classes
  (`crates/hive-core/src/proto.rs:145-192`: Node, Bun, Python, Container,
  Wasmer, Command). Warp is a JS/Python engine; it cannot be primary over
  container, raw ELF or WASIX workloads.
- `crates/hive-cloud/src/resources.rs:29-45,125-165` probes and advertises
  capability (`None` = NOT CAPABLE); `schedule.rs:128-140` gates placement;
  every backend calls `env_clear()` and AGENTS.md forbids tenant env
  inheritance. Warp's Go embedding API defaults to **no host at all** (no files,
  sockets, processes or env), which is a different and stronger contract than
  our `$PORT` server cells; the CLI grants real host access. Adopting it would
  need a new Runtime variant, a new probed capability bit, a placement
  predicate, contract-binding updates and a digest-pinned artifact discipline -
  a roll needing the operator's word.
- AGENTS.md: "Capability is PROBED and ADVERTISED, never assumed"; Litebox is
  NOT Firecracker/gVisor isolation. Warp's arena is a genuine memory-safety
  boundary, which is its most interesting property, but swapping the serving
  substrate is a security decision, not a runtime swap.
- Maturity: 1-day-old repo, 1 star, no releases, pre-1.0, "under active
  development". Its own benchmark says it is ~3.9x slower than Node on Next.js
  SSR. Adopting it as *primary* would be a regression on performance as well as
  compatibility.

## 7. Adversarial verification

Bounded low-effort workflow `wf_06008d58-43d` (3 lenses + 2 refuters). Two
lenses returned, both `arbitrary_node_supported=false`,
`native_addons_supported=false`, `nextjs_supported=false`, high confidence:
`integration-cost` gave 14 file:line evidence items / 11 blockers, and
`nextjs-claim` gave 12 evidence items / 4 blockers. Note the `nextjs=false`
verdict answers the question **as asked** (arbitrary, unmodified Next.js); the
`nextjs-claim` lens explicitly says its steelman "holds only in a narrow,
reconfigured form: warp can run a hand-built `output: 'standalone'` production
server whose start script is rewritten ... after an offline `next build` under
REAL Node with dependencies pre-installed ... with every reachable native
`.node` addon removed and the whole distribution AOT-recompiled into a sealed
`.warp` archive". That matches section 5's QUALIFIED YES.

The `integration-cost` lens independently names the new Runtime variant
(`proto.rs:125-135` and its explicit "No new variant" warning at 168-170), the
new `NodeInfo` capability field + probe, a third `InterpreterNeeds` flag wired
through `place_for_project`/`dispatch_fallbacks`, `env_clear()`, the V8-specific
Litebox `NODE_OPTIONS` bind shim (`litebox-bind-shim.js`), and the operator-
authorized roll. It also warns that mislabeling warp as `Runtime::Node` would
assert V8-only behaviour (`NODE_COMPILE_CACHE` gating) the engine does not have.
Both lenses corroborated the live probes with source lines; neither re-ran the
warp binary itself. The third lens (`pro-native`) and both refuters had not
returned when committed, so **no synthesis verdict is claimed**; the verdict
stands on the live witnesses in section 3 and upstream source, not the swarm.

## 8. Where warp IS interesting (narrow, opt-in, not primary)

- As an **untrusted-code sandbox** for a reviewed subset of pure-JS Node apps or
  Python 3.12 scripts, where a hard memory cap, interrupt/deadline, and
  "no ambient authority" are the point. Its security model is more convincing
  than most JS-in-WASM substrates.
- As a **secondary runtime** for Next.js apps already built in standalone mode
  with no native addons, once a compatibility matrix over OUR workload classes
  exists and 1.0 lands.
- Not for `sharp`/`@next/swc`/`better-sqlite3`/`bcrypt`/`node-gyp` apps, not for
  Bun globals, not for `next dev`/`next start`, not for arbitrary
  create-next-app trees, not as the universal primary runtime.

No test files were written. No push, no roll, no DNS write, no persistent host
edit, no tenant state mutation. Local commit only.
