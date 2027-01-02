# EIA roadmap

[README](../README.md) · [Architecture](ARCHITECTURE.md) · [Benchmarks](BENCHMARKS.md) · [Quickstart](QUICKSTART.md) · [Contributing](../CONTRIBUTING.md) · [Original v1 spec](../SPEC.md)

This is a **proposal list**, not a promise of shipped features. The current package and latest published release checked for this document are v0.2.0. [CHANGELOG.md](../CHANGELOG.md) records the release; the current [issue queue](https://github.com/shayen71421/eia/issues) is the source for assigned or completed work. Avoid duplicating an active issue or PR.

## Near term

- **Measure Adaptive's GET path.** The [benchmark record](BENCHMARKS.md#post-v020-lru-slot-index-experiment-not-retained) shows higher Adaptive overhead and a reverted slot-backed LRU experiment. Profile candidate map/index updates, allocation, lock wait, and transport separately with alternating builds and drift checks before changing indexes or lock cadence. Preserve cost-only semantics and exact tie-breaking.
- **Finish focused test and tooling issues.** Existing [good first issues](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) cover bounded parser/protocol, policy, accounting, and metrics edges. [Help-wanted issues](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22) include differential replay, contention diagnostics, and benchmark teardown. Check assignments before starting.
- **Keep measurements reproducible.** Continue the opt-in four-track benchmark workflow, report server/tool versions and raw samples, separate synthetic cost assumptions from real hit-rate traces, and record unfavorable findings.

## Next milestones to discuss

- Calibrate logical <code>ENTRY_OVERHEAD</code> and simulator metadata estimates against allocator RSS under varied key/value sizes.
- Explore bounded, explicitly labeled latency-proxy cost inference only after defining cardinality and decay rules. Observed latency is not a provider bill.
- Consider opt-in Shadow LRU sampling or disablement with explicit semantics for missing counterfactual savings. Neither exists in v0.2.0.
- Explore access control and TLS deployment guidance as separately scoped proposals, with security review before implementation.
- Revisit adaptive candidate/index representation only after a measured, equivalence-checked experiment. The current LRU slot experiment is a negative result, not a pending feature.

## Current boundaries

EIA v0.2.0 is an in-memory RESP2 subset with one state mutex. It does not implement full Redis compatibility, built-in auth/TLS, persistence/WAL, replication, Lua, io_uring, or ML eviction. These are not implied by this roadmap. Large v2 proposals should start with an issue or [discussion](https://github.com/shayen71421/eia/discussions), as [CONTRIBUTING.md](../CONTRIBUTING.md) requests. The immutable [SPEC.md](../SPEC.md) remains the historical v1 record.
