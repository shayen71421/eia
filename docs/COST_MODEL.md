# EIA cost model

[README](../README.md) · [Architecture](ARCHITECTURE.md) · [Quickstart](QUICKSTART.md) · [Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md) · [Contributing](../CONTRIBUTING.md) · [Original v1 spec](../SPEC.md)

All stored costs and accumulated financial totals are integer micro-USD. Each entry snapshots its resolved `Cost { micro_usd: u64 }` and optional class name at write time. Updating a named class changes subsequent SETs and lease commits only; existing entry costs and GDSF priorities do not change retroactively. An explicit class name must resolve even if `COST_MICROUSD` overrides its amount.

Cost resolution is deterministic: explicit `COST_MICROUSD`, then named `CLASS`, then supplied `COST_MS × --ms-to-microusd`, then observed lease fill time times that rate, then zero. Multiplication saturates. Without a configured rate, milliseconds remain telemetry only. Observed fill latency includes scheduling and network delays and is not a measurement of pure compute time.

Observed fill time is priced from the full elapsed duration, not from whole milliseconds: `ceil(elapsed_ns × rate / 1,000,000)` micro-USD, in integer arithmetic. The result rounds up once, so with a nonzero rate every fill with a nonzero elapsed time costs at least 1 micro-USD, and a whole number of milliseconds costs exactly `ms × rate`. At a rate of 1,000 a 250 µs fill costs 250 micro-USD. The `observed_fill_ms` kept on each lease-filled entry is telemetry and still drops the fraction, so it reads 0 for a fill under 1 ms.

GDSF priority is `L + floor(F × C × 2^24 / S)` using saturating `u128` arithmetic. `F` starts at configured 0 or 1 and grows on access; `C` is the snapshotted micro-USD cost; `S` is the already accounted entry size. `L` becomes the evicted entry's priority. Ties evict the oldest sequence ID first. `S = key length + value length + ENTRY_OVERHEAD`, where `ENTRY_OVERHEAD = 64` is an accounting estimate, **not actual allocator RSS**. The overhead is added once inside the engine and never added again in GDSF.

Shadow LRU stores metadata only and simulates the same logical byte and entry limits. Its separate `shadow_metadata_bytes` estimate is `key length + 64` per shadow entry, outside simulated cache capacity. Each simulated policy fills its own misses.

| Read | What happens |
|---|---|
| Production hits, simulator misses | Charge the known cost once and admit the entry's logical size and absolute deadline under the simulator's own policy. |
| Production misses, simulator hits | Update simulated recency and frequency on the read. A successful fill charges production only. It leaves the simulator's history, size and deadline alone. |
| Both miss | Charge both and admit simulated metadata when the fill succeeds. A missing GET alone has no known cost. |
| Both hit | Update both access histories. Neither pays a fill cost. |

A SET with a live miss observation counts as its fill. Without one it overwrites all simulators without charging a read. This convention assumes that an application normally fills its misses. A coincidental write to the same key within the observation window can be indistinguishable from a fill. Simulated loads on production hits reuse the remaining lifetime of the known entry. EXPIRE applies independently wherever the key is live, while only production determines the reply.

`eviction_savings_micro_usd = shadow_lru_cost_micro_usd - production_cost_micro_usd` is a signed, saturating difference. **`stampede_avoided_micro_usd` is a WAIT-reply-weighted estimate, not measured prevented fill expenditure.** The preserved v1 formula adds `coalesced_waits × committed_cost_micro_usd` only after a successful lease commit. `coalesced_waits` counts WAIT replies, including retries by one client, not unique clients. Neither field is added to eviction savings. `contended_lease_commits` counts successful commits whose lease saw at least one WAIT reply; it does not count unique clients, actual prevented fills, or aborted, expired, or invalidated leases. It needs no waiter identity set and resets with the other counters on `COST.STATS RESET`. Shadow savings are counterfactual estimates, not guaranteed realized cash savings. USD strings and hit/miss/savings ratios are derived only when presenting JSON; underlying financial accounting uses no floating-point values.

Adaptive mode applies the same read and fill rules to each of its LRU, LFU, and GDSF-f1 metadata candidates. It never prices a GET-only miss until a successful fill reveals cost. Candidate and actual production costs accumulate in integer micro-USD over successive evaluation windows. The controller compares the best alternative candidate with **observed active production** expenditure; a long-lived candidate index can diverge from a production index rebuilt after a switch. The gain threshold is checked in basis points with saturating integer arithmetic. This estimate controls eviction only in opt-in adaptive mode. The ordinary Shadow LRU savings counter and stampede avoidance remain separate from the controller's window counters.

**Window-boundary attribution:** A read increments `window_ops`, but an unfilled miss adds no cost. Evaluation runs after a hit or successful write once the read threshold is reached, then resets window costs. If a miss remains pending across that reset, a later successful fill charges the **new current window** (provided its bounded pending record is still unexpired), although the read counted in the previous window. Expired or displaced pending records are never charged. Window costs therefore follow when a cost becomes known, not a retroactive read-time allocation.

## Lease attribution

GET observations expire after `--pending-miss-ttl-ms` milliseconds (default 30000, range 1 to 9223372036854775807). A fill at or after that deadline is not charged to the earlier miss. A longer lifetime keeps records longer but does not raise their number, which stays capped at `--max-entries`. At capacity the earliest deadline leaves first, with insertion order breaking ties. A lease grant replaces any ordinary observation for its key. Reads during that lease still count and update access history, but the original lease observation determines which policies pay at commit. Grant observations expire with their leases. A GET after expiry starts a fresh observation, even between sweep ticks.
