# EIA architecture

[README](../README.md) · [Quickstart](QUICKSTART.md) · [Protocol](PROTOCOL.md) · [Cost model](COST_MODEL.md) · [Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md) · [Contributing](../CONTRIBUTING.md) · [Original v1 spec](../SPEC.md)

EIA has a Tokio RESP2 listener and a lightweight Tokio HTTP listener for <code>GET /metrics</code>. The cache is in memory; the server does not provide persistence, replication, authentication, or TLS.

~~~mermaid
flowchart LR
  Socket[TCP socket] --> Connection[server::connection::handle_connection]
  Connection --> Parser[protocol::parser::parse_frame]
  Parser --> Dispatch[protocol::commands::run]
  Dispatch --> State[state::ServerState]
  State --> Cache[engine::Cache and EvictionPolicy]
  State --> Lease[lease::LeaseCoordinator]
  State --> Shadow[shadow::ShadowLru]
  State --> Adaptive[state::AdaptiveController]
  State --> Econ[economics::CostClasses and CostStats]
  Sweep[server::runtime::run_with_limit interval] --> State
  HTTP[metrics::prometheus::run_with_limit] --> State
~~~

## Module map

| Path | Responsibility / useful symbol |
|---|---|
| <code>src/config.rs</code>, <code>src/main.rs</code> | Clap CLI and listener/state setup; <code>Cli</code>, <code>main</code>. |
| <code>src/server/connection.rs</code> | Bounded per-connection input, ordered pipelined replies, 64 KiB bounded reply buffer, QUIT close; <code>handle_connection</code>. |
| <code>src/server/runtime.rs</code>, <code>src/server/limit.rs</code> | RESP accept loop, connection cap, 100 ms periodic expiry sweep; <code>run_with_limit</code>. |
| <code>src/protocol/parser.rs</code>, <code>src/protocol/encoder.rs</code>, <code>src/protocol/commands.rs</code> | RESP2 frames, reply encoding, command validation and dispatch; <code>parse_frame</code>, <code>encode</code>, <code>run</code>. |
| <code>src/state/mod.rs</code>, <code>src/state/pending.rs</code>, <code>src/state/adaptive.rs</code> | Atomic read/write path, bounded pending observations and three adaptive candidates; <code>ServerState</code>, <code>PendingReads</code>, <code>AdaptiveController</code>. |
| <code>src/engine/cache.rs</code>, <code>src/engine/entry.rs</code>, <code>src/engine/{lru,lfu,gdsf,adaptive}.rs</code> | Production entry ownership, logical admission/size, policy indexes and switching; <code>Cache</code>, <code>Entry</code>, <code>EvictionPolicy</code>. |
| <code>src/shadow/simulator.rs</code> | Metadata-only LRU counterfactual; <code>ShadowLru</code>. |
| <code>src/lease/coordinator.rs</code> | Monotonic fencing tokens and active grants; <code>LeaseCoordinator</code>. |
| <code>src/economics/{cost,cost_class,accounting,stats}.rs</code> | Integer micro-USD resolution, write-time class snapshots, counters and JSON reporting. |
| <code>src/metrics/prometheus.rs</code> | Bounded HTTP header handling and Prometheus exposition; <code>render</code>, <code>run_with_limit</code>. |

## Request lifecycle and lock boundary

<code>handle_connection</code> reads a partial frame into a bounded buffer, calls <code>parse_frame</code>, and dispatches complete frames in order. Each command locks the shared <code>Arc&lt;std::sync::Mutex&lt;ServerState&lt;_&gt;&gt;&gt;</code>, mutates or snapshots synchronous state, then **drops the guard before any socket write or other await**. Encoded replies are batched up to 64 KiB; QUIT flushes preceding replies before closing. Bad framing returns an error and closes that connection. The parser limits arrays to 1,024 elements, bulk strings to 16 MiB, nesting to 16, and an encoded command to 33 MiB. See [protocol limits](PROTOCOL.md).

On GET, <code>ServerState::get</code> checks production expiry and the active policy, then updates Shadow LRU and, in adaptive mode, the metadata-only LRU/LFU/GDSF-f1 candidates. A miss has no invented cost: a bounded pending observation may be priced when a later SET or lease COMMIT supplies a cost. Direct SET without a pending miss updates simulators without charging a read. [Cost attribution](COST_MODEL.md) specifies the cases.

Production <code>Cache</code> stores <code>Bytes</code> keys and values, resolved cost, class snapshot, logical accounted size, frequency, sequence, and optional expiry. Admission checks size and limits before replacing or evicting. LRU orders by sequence, LFU by frequency then recency, and GDSF by fixed-point priority then sequence. The entry's accounted size already includes <code>ENTRY_OVERHEAD = 64</code>; GDSF does not add it again. Expirations and memory evictions are distinct counters.

Shadow LRU stores no value bytes and cannot change production decisions. Adaptive's candidates likewise store metadata only and enforce the same logical entry/byte caps. Their **estimated metadata bytes are separate and additive**; neither is part of the production logical byte cap. Adaptive switches the production policy only after a completed cost window passes its gain/cooldown rules; the switch re-indexes resident entries without dropping their values or changing class snapshots or TTLs. It remains cost-only on unpriced traffic.

<code>LeaseCoordinator</code> uses one monotonic token counter and one active lease per key, with no permanent per-key tombstones. DEL, direct SET, EXPIRE with a nonpositive TTL, and FLUSHDB invalidate matching grants. WAIT replies do not create a second production miss. A commit checks its exact unexpired token and validates options before consuming the grant.

The RESP loop sweeps expired production, shadow, lease, and pending records every 100 ms; relevant key operations also expire lazily. <code>INFO</code>, <code>COST.STATS</code>, and <code>/metrics</code> snapshot under the same lock. JSON formatting or socket I/O follows after release where applicable. See [observability and accounting](COST_MODEL.md).

## Where to make a focused change

- RESP syntax or reply: <code>src/protocol/</code>, then <code>tests/resp_integration.rs</code> or <code>tests/resp_boundaries.rs</code>. Coordinate with an existing issue/PR before editing shared tests.
- Cache policy or admission: <code>src/engine/</code>, then <code>tests/engine.rs</code>, <code>tests/gdsf.rs</code>, <code>tests/lfu.rs</code>, and relevant replay tests. Preserve exact tie ordering and cost arithmetic.
- Leases or read attribution: <code>src/lease/</code> and <code>src/state/</code>, then <code>tests/leases.rs</code> and <code>tests/shadow.rs</code>.
- Stats/HTTP: <code>src/economics/stats.rs</code> or <code>src/metrics/prometheus.rs</code>, then <code>tests/economics.rs</code> and <code>tests/metrics_http.rs</code>.
- Benchmarks: <code>benches/</code> or <code>scripts/bench/</code>. Run the relevant replay/tests and record hardware, interleaved rounds, drift, and negative results in [BENCHMARKS.md](BENCHMARKS.md).

Read [CONTRIBUTING.md](../CONTRIBUTING.md) and the immutable [v1 spec](../SPEC.md) before changing behavior.
