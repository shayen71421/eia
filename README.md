<p align="center"><img src="docs/assets/eia-banner.svg" alt="EIA: a Rust RESP2 cache with cost-aware eviction" width="100%"></p>

# EIA

[![CI](https://github.com/shayen71421/eia/actions/workflows/ci.yml/badge.svg)](https://github.com/shayen71421/eia/actions/workflows/ci.yml) [![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE) [![v0.2.0](https://img.shields.io/badge/release-v0.2.0-blue.svg)](https://github.com/shayen71421/eia/releases/tag/v0.2.0)

EIA is an in-memory Rust cache server implementing a [RESP2 command subset](docs/PROTOCOL.md). It combines cost-aware eviction, opt-in Adaptive policy selection, server-side fencing leases, Shadow LRU comparison, and Prometheus metrics. Current package and release: **v0.2.0**.

[Architecture](docs/ARCHITECTURE.md) · [Benchmarks](docs/BENCHMARKS.md) · [Quickstart](docs/QUICKSTART.md) · [Roadmap](docs/ROADMAP.md) · [v1 spec](SPEC.md) · [Contributing](CONTRIBUTING.md) · [Good first issues](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) · [Help wanted](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22)

## Why this exists

A hit rate treats a cheap cached value and an expensive recomputation alike. EIA lets writes carry integer micro-USD costs or named cost classes. GDSF weighs that cost with size and frequency; optional Adaptive compares metadata-only LRU, LFU, and GDSF-f1 candidates using **known** fill costs. Unpriced traffic stays unpriced: Adaptive does not invent a unit cost. Cost classes are snapshotted on write.

A lease grants one client a fencing token to fill a missing key while competitors receive WAIT. A separate Shadow LRU estimates what the same logical cache limits would have cost under LRU. Its eviction-savings estimate is **counterfactual**, not realized cash savings. The v1 stampede counter is **WAIT-reply-weighted and retry-inclusive**, not a count of unique clients or measured prevented expenditure. See [cost accounting](docs/COST_MODEL.md) and [design decisions](docs/DESIGN_DECISIONS.md). EIA builds on established GDSF, lease, single-flight, and adaptive caching ideas; it does not claim to invent them.

## Verified benchmark snapshot

These are five-sample, same-job snapshots on shared four-vCPU GitHub VMs. Each 64-client, P=16 GET sample used 200,000 requests. Policies/servers ran in rotated order; shared-host drift and different CPUs limit cross-run inference. [The full benchmark record](docs/BENCHMARKS.md) includes methods, variance, other workloads, and negative results.

| Median ops/s, 64-client GET P=16 | Run #7 Xeon 6975P-C | 2026-12-27 EPYC 9V74 |
|---|---:|---:|
| EIA LRU | 414,079 | 589,970 |
| EIA GDSF | 374,532 | 571,429 |
| EIA Adaptive | 149,031 | 243,013 |
| Redis | 1,869,159 | 1,333,333 |
| Valkey | 1,834,862 | 1,324,503 |
| Memcached | 676,977 | 304,829 |

Within those respective jobs, EIA LRU was 2.78× and 2.43× faster than Adaptive; Redis was 4.51× and 2.26× faster than EIA LRU. Memcached used a separate ASCII client and different memory accounting, so its row is not a direct RESP2 comparison. Cross-job differences do **not** prove a speedup.

In a **synthetic, assumed-cost** eviction trace, GDSF reached 64.9% hits and 24,531,900 µUSD estimated recomputation cost versus LRU's 51.7% and 49,207,800 µUSD; Adaptive reached 63.9% and 26,521,000 µUSD. These are assumptions, not billed savings. On the **real Wikimedia 2019 500,000-request read-only slice**, LFU led at the 10% byte cap: 26.886% hits versus 23.386% for LRU, zero-cost GDSF-f1, and cost-only Adaptive. The separate TTFB experiment is a latency proxy, **not** verified origin cost or USD.

A post-v0.2.0 slot-backed LRU experiment passed equivalence checks but showed **no repeatable speedup**; its Adaptive state GET median rose from 1,009 to 1,458 ns/op in sequential-block local samples. The change was reverted. [Read the negative experiment and drift caveat](docs/BENCHMARKS.md#post-v020-lru-slot-index-experiment-not-retained).

## How requests flow

~~~mermaid
flowchart LR
  C[RESP2 client] --> P[server::connection + protocol::parser]
  P --> D[protocol::commands]
  D --> S[Single Mutex: state::ServerState]
  S --> E[engine::Cache + active policy]
  S --> L[lease::LeaseCoordinator]
  S --> A[shadow::ShadowLru + AdaptiveController]
  S --> K[economics::CostClasses + CostStats]
  W[server::runtime periodic sweep] --> S
  M[metrics::prometheus /metrics] --> S
~~~

Each command releases the state lock before socket I/O awaits. Production entries and policy indexes share logical byte/entry limits; simulator metadata is reported separately. [Architecture details](docs/ARCHITECTURE.md).

## Quickstart

Rust stable with edition 2024 support is required.

~~~sh
git clone https://github.com/shayen71421/eia.git
cd eia
cargo build --release --locked
target/release/eia --host 127.0.0.1 --port 6379 --metrics-port 9090 --eviction-policy gdsf --initial-freq 1
~~~

In another terminal, with <code>redis-cli</code> installed:

~~~sh
redis-cli PING
redis-cli COST.CLASS.SET sql:heavy 2500
redis-cli SET report payload CLASS sql:heavy EX 60
redis-cli GET report
redis-cli COST.STATS
redis-cli COST.STATS TOPKEYS 5
curl http://127.0.0.1:9090/metrics
~~~

To try a lease, run <code>redis-cli --raw CACHE.LEASE.ACQUIRE missing-key</code>. If it returns LEASE, use the **token from that reply**:

~~~sh
redis-cli CACHE.LEASE.COMMIT missing-key TOKEN_FROM_ACQUIRE result COST_MICROUSD 800
~~~

A competing acquire returns WAIT. See the [step-by-step walkthrough](docs/QUICKSTART.md), [protocol syntax](docs/PROTOCOL.md), and <code>target/release/eia --help</code>. EIA implements a RESP2 subset, not full Redis.

## Engineering boundaries

- Cost accounting uses integer micro-USD; decimal USD and ratios are presentation only.
- <code>ENTRY_OVERHEAD = 64</code> is added once to logical entry size, not a measure of allocator RSS.
- Policy eviction and tie-breaking are deterministic; named cost classes use write-time snapshots.
- One <code>Arc&lt;std::sync::Mutex&lt;ServerState&lt;_&gt;&gt;&gt;</code> protects state; no guard crosses an <code>.await</code>.
- Eviction savings and stampede estimates remain separate. <code>SPEC.md</code> is the preserved original v1 record.

## Contributing and status

Start with [CONTRIBUTING.md](CONTRIBUTING.md), then browse [good first issues](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) or [help-wanted tasks](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22). Before a PR, run:

~~~sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
~~~

For server/CLI changes, also run <code>cargo build --release</code>. The [roadmap](docs/ROADMAP.md) distinguishes current work from proposals.

## Limitations and further reading

EIA has no built-in authentication, TLS, persistence, or replication. It has one in-memory state mutex, approximate logical memory accounting, and a deliberately limited RESP2 command set. Manual cost assignment can be cumbersome; observed fill latency converted via <code>--ms-to-microusd</code> is only a proxy for spend. See [Architecture](docs/ARCHITECTURE.md), [Cost model](docs/COST_MODEL.md), [Protocol](docs/PROTOCOL.md), [Benchmarks](docs/BENCHMARKS.md), [Design decisions](docs/DESIGN_DECISIONS.md), [Changelog](CHANGELOG.md), [Security](SECURITY.md), and [Code of conduct](CODE_OF_CONDUCT.md).

The project was renamed from EZÃ/eza because <code>eza</code> already names an <code>ls</code> replacement. [SPEC.md](SPEC.md) remains unchanged as the original v1 specification.
