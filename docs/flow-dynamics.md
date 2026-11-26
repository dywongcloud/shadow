# Flow dynamics: what the Navier-Stokes family does and does not say here

Status: 2026-11-26. Decision record for "apply Navier-Stokes to network flow,
fluid compute, scaling, reconciliation, spikes, failover and replication".

Provenance, stated plainly: three adversarial swarms were launched for this
(research `wf_d551cc2e-dd2`, a 12-subsystem flow audit `wf_a02f39c1-484`, a
10-family invariant sweep `wf_1f7be018-53e`). All three died on the account
usage limit with ZERO completed results (0 sources fetched, 0 subsystems
mapped, 0 families swept). Nothing below is swarm-verified. Section 1 is the
author's mapping with the primary sources NAMED but not re-fetched in this
run; section 3 is measured on the fleet and in this tree.

## 1. The mapping, tagged

Tags: THEOREM (a proved result in a stated regime), APPROXIMATION (a model
with a regime), ANALOGY (suggestive, no proof), DOES NOT APPLY.

| Fluid concept | Counterpart on this platform | Tag | What it is good for |
| --- | --- | --- | --- |
| Continuity: d(rho)/dt + div(rho u) = s | dQ/dt = arrivals - departures for every queue, pool, slot table, pending map and cache | THEOREM (exact bookkeeping; stability of the stochastic network follows from its fluid model, Dai 1995) | Finding leaks and unbounded stores |
| Momentum equation (inertia, advection of momentum, viscosity acting on velocity) | None. Packets and requests carry no momentum | DOES NOT APPLY | Stops over-reading. Full Navier-Stokes does not govern a packet network |
| Pressure as the Lagrange multiplier of incompressibility | Congestion price as the multiplier of a link or node capacity constraint (Kelly, Maulloo, Tan 1998; Low and Lapsley 1999) | ANALOGY at the PDE level, exact at the level of constrained optimisation (both are multipliers of a constraint) | Explains why backlog or price, not raw rate, is the routing signal |
| Darcy / creeping flow: u = -(k/mu) grad p | Backpressure / max-weight: send along the largest backlog differential (Tassiulas and Ephremides 1992) | THEOREM for throughput optimality of max-weight; the Darcy reading is an ANALOGY | Route load down a FRESH backlog gradient |
| Viscous diffusion: nu * Laplacian(u) | Diffusion load balancing and gossip averaging on the graph Laplacian; rate set by the spectral gap (Cybenko 1989; Boyd, Ghosh, Prabhakar, Shah 2006) | THEOREM (linear iteration) | Rounds for a gossiped view to converge |
| Burgers / LWR kinematic waves, shocks, Rankine-Hugoniot speed (Lighthill and Whitham 1955; Richards 1956) | Congestion fronts in tandem queues; TASEP converges to inviscid Burgers (Rost 1981); a conservation-law packet model on networks exists (D'Apice, Manzo, Piccoli 2006) | THEOREM in the hydrodynamic limit of specific particle models; APPROXIMATION for a real network | Backlog growth and drain time after a step |
| Euler with relaxation (Payne 1971; Aw and Rascle 2000; Zhang 2002), jamitons (Flynn et al. 2009) | Reconcile loops as relaxation toward desired state; self-sustained congestion resembles a metastable failure (Bronson et al. 2021; Huang et al. 2022) | ANALOGY. No theorem links jamitons to distributed-systems metastability. Daganzo 1995 shows second-order traffic models can be unphysical | Hysteresis intuition only |
| Reynolds decomposition: mean plus fluctuation | Fluid limit plus a diffusion correction: N = R + beta * sqrt(R) (Halfin and Whitt 1981) | THEOREM for many-server heavy traffic; the Reynolds reading is an ANALOGY | Warm-pool headroom grows like sqrt(load), not linearly |
| Reynolds number, turbulence | Nothing defensible. Self-similar traffic comes from heavy-tailed sources (Leland, Taqqu, Willinger, Wilson 1994), not from the advective nonlinearity | DOES NOT APPLY as a literal claim | Do not publish a "network Reynolds number" |
| CFL condition: dt <= dx / speed | An actuator must not act faster than its information arrives; for linearised rate control gain * delay stays under about pi/2 (Johari and Tan 2001) | THEOREM for that delay-differential model; APPROXIMATION elsewhere | Timer consistency: reconcile period versus signal age |
| (none) | Choosing the least-loaded target from STALE load herds every chooser onto it; sampling d choices is robust (Mitzenmacher 2000, 2001) | THEOREM (mean-field limit) | Placement from a gossiped view |

The useful core is therefore not Navier-Stokes itself but its inertia-free
relatives: conservation laws, diffusion on a graph, and delayed feedback.

## 2. Quantities an operator can measure

Stated formulas. NOT measured on this fleet in this run, except section 3.

- Utilisation rho = lambda / mu. Backlog under a step: B(t) = (lambda - mu) * t.
  Drain after the step: T = B / (mu - lambda).
- Staffing: N = R + beta * sqrt(R) with offered load R = lambda / mu.
- Losing one of N equal regions needs rho < (N - 1) / N beforehand.
- Failover transient: peak backlog is about (shifted rate) * (cold-start time).
- Replication: lag' = write rate - apply rate; catch-up = lag / (apply - write).
- Gossip: rounds to accuracy eps scale like log(1/eps) / log(1/lambda_2).
- Feedback: gain * delay margin for every loop that acts on a delayed signal.

## 3. Worked example, measured: the 2026-11-26 chain-head disk incident

The conservation law for the litebox runtime-archive store on one node:

    dS/dt = (publish rate - reap rate) * archive size

A runtime key was `node:<canonical binary path>` and a reference never dropped
an old key, so the GC keep-set was everything ever published: reap rate = 0.
Rolling Node 24 changed the resolved path (`/usr/bin/node-22` to
`/usr/local/node-v24.22.3-linux-x64/bin/node`), so every cold start published
a second archive while the first stayed pinned.

Measured on fc-sanjose (the owner-chain head):

| Quantity | Value |
| --- | --- |
| Image references / runtime archives / size | 3926 / 987 / 331 GiB |
| Free before the roll | 5.3 GiB of 2.0 TiB |
| New archives written by the storm | 113 files, 36.8 GiB (about 330 MiB each) |
| Measured fill rate after 6 GiB was freed | 6.0 to 3.7 GiB in about one minute |
| References pinning two runtime keys | 113 of 3926 |
| ext4 root reserve | 1310714 blocks = 5.0 GiB |
| Contract-flush errors while full | 5097 in 6 minutes (about 14 per second) |
| Same storm elsewhere | fc-sanjose-7: 31 files, 20.3 GiB, 860 GiB free. fc-phoenix: 7 files, 4.3 GiB, 152 GiB free |

Two effects compounded it. Root could still write into the reserve while
unprivileged tenant containers saw zero bytes, so managed PostgreSQL panicked
on every checkpoint (`could not write ... replorigin_checkpoint.tmp`) long
after the control plane looked alive. And a positive feedback: a full disk made
the flush loop log one error per failed segment per tick onto that same disk.

Containment on fc-sanjose only: the Node 24 symlinks this run created were
removed and the install renamed to `.held`, restoring `/usr/bin/node-22`; zero
runtime archives have been published since. Space was recovered from a
buildah package cache (12 GiB), unreferenced pnpm store entries (0.9 GiB) and
`/tmp/hive-verify` (6.6 GiB, a source copy last modified 2026-09-02 with no
open handles). Result: 9.0 GiB free, 0 no-space errors, 0 PostgreSQL panics.

## 4. What shipped locally (not pushed, not rolled)

- `hive_backend::litebox::superseded_runtime_keys`: one live key per runtime
  kind. `write_runtime_reference_locked` retires the others on publish, and a
  cache HIT retires them too, so a node whose path changed BACK still sheds the
  stale key; GC then reaps the archive under its existing grace and fraction
  guards. A retirement failure never fails a launch.
- `artifact_build_admissible` + `disk_available_bytes`: a runtime archive is
  refused BEFORE it is written unless it fits above `HIVE_DISK_FLOOR_MIB`,
  with the established `no capacity:` wording. The probe is the unprivileged
  figure (`f_bavail`) and is shared with the Firecracker lane.
- `contract_flush_retry_secs`: the flush loop backs off 5, 10, 20, 40, 60 s
  while failing and returns to the configured interval on success; one line
  per contract with a segment count instead of one per segment.
- `ansible/roles/prerequisites`: the Node 24 step refuses a litebox host that
  cannot absorb the re-archive, sized from the running binary (a hive-node
  that retires keys needs only the floor; one that does not needs the whole
  runtime cache again).
- Witness: `hive-cloud --flow-probe` runs those primitives on the measured
  values and exits non-zero unless each decides correctly.

Already correct, checked rather than assumed: `resources::disk_free_gb`
clamps a measured value to at least 1, so a full disk is never gossiped as the
0 = UNKNOWN sentinel that placement admits.

## 5. HOLD: needs the operator's word

| Item | Why it is held |
| --- | --- |
| Push and roll of section 4 | A second fleet restart the day after the first one caused an incident. Until it rolls, fc-sanjose-7 and fc-phoenix keep both archive generations (they have the room) |
| Node 24 on fc-sanjose | Held on Node 22. Re-converge only after the roll above AND real free space; the new Ansible guard enforces that |
| fc-sanjose reclaim | 36.8 GiB of unused v24 archives (needs their keys retired first, which the roll does), `guardian.stuck-20260930-092436` 18 GiB, other `/tmp` scratch about 8 GiB, 25 old binaries in `/root` 2.9 GiB, and the 598 GiB litebox cache behind 3926 references. Only 4 GiB is usable by tenants today |
| Region failover (`region-failover-20261124`) | Unchanged: no live two-node witness of a dead owner being served |
| AAA closure (`aaa-finishline-closure-2026-11-16`) | NOT closed: the sweep it requires did not complete |
