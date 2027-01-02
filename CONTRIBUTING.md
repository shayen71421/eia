# Contributing to EIA

Use Rust stable with edition 2024 support. From the repository root:

~~~sh
cargo build
cargo test
~~~

## Where to start

Browse [good first issues](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) or [help-wanted tasks](https://github.com/shayen71421/eia/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22), and check for an existing assignee or PR. An issue comment before starting helps coordination, but is not required for a small fix. The [architecture map](docs/ARCHITECTURE.md) and [quickstart](docs/QUICKSTART.md) provide context.

| Area | Start here | Focused check |
|---|---|---|
| RESP2 commands and framing | <code>src/protocol/</code>, <code>tests/resp_boundaries.rs</code>, <code>tests/resp_integration.rs</code> | <code>cargo test --test resp_boundaries</code> |
| Cache policies and economics | <code>src/engine/</code>, <code>src/economics/</code>, <code>tests/engine.rs</code>, <code>tests/economics.rs</code> | <code>cargo test --test engine --test economics</code> |
| Leases, Shadow LRU, Adaptive | <code>src/lease/</code>, <code>src/shadow/</code>, <code>src/state/</code>, <code>tests/leases.rs</code>, <code>tests/adaptive.rs</code> | <code>cargo test --test leases --test adaptive</code> |
| Metrics and benchmark scripts | <code>src/metrics/</code>, <code>tests/metrics_http.rs</code>, <code>scripts/bench/</code> | <code>cargo test --test metrics_http</code> and Python unittest below |

Keep a PR scoped to one issue or coherent change; coordinate before editing a test or script another contributor owns. A PR description should say what changed, which checks ran, and any benchmark impact when engine or policy code changes. If an AI tool materially helped write code or tests, briefly state what it helped with and what you verified yourself; there is no requirement to use one.

## Required checks

Before opening a PR, run:

~~~sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
~~~

For server or CLI changes, also run <code>cargo build --release</code>. Add focused integration tests under <code>tests/</code> for observable behavior. For Python benchmark-script changes, run:

~~~sh
python3 -m unittest discover -s scripts/bench -p "test_*.py"
python3 -m py_compile scripts/bench/*.py
~~~

Reproduce policy or engine benchmarks with <code>cargo bench --bench workloads</code>, <code>cargo bench --bench workloads -- --large</code>, <code>cargo bench --bench workloads -- --realistic</code>, and <code>cargo bench --bench eviction -- --noplot</code>. Record **actual** output, including unfavorable results and runtime overhead, in [BENCHMARKS.md](docs/BENCHMARKS.md). For transport or policy A/B work, rotate/interleave run order, retain raw samples and a drift sentinel where possible, and report CPU, OS, compiler, binary profile, warmup, rounds, variance, and protocol/tool differences. A small synthetic fixture is a format check, not real traffic.

## Invariants

- Financial accounting uses integer micro-USD (<code>u64</code>, <code>u128</code>, or signed <code>i128</code> for savings). Floating point is for presentation ratios only.
- GDSF uses fixed-point priority and the already accounted entry size. <code>ENTRY_OVERHEAD</code> is added exactly once.
- Shared state has one <code>Arc&lt;std::sync::Mutex&lt;ServerState&lt;_&gt;&gt;&gt;</code> boundary. Never hold its guard across <code>.await</code>.
- Eviction order and tie-breaking must remain deterministic and verified.
- Eviction savings and stampede-avoidance savings remain separate.
- Benchmark claims require reproduced runs; report negative results and runtime overhead.
- <code>SPEC.md</code> is the immutable original v1 specification record.

Open an issue or discussion before a large v2 proposal such as auth/TLS, persistence or WAL, replication, Lua, ML eviction, or a heavy HTTP framework. Use clear commit messages and reference the issue a PR addresses.
