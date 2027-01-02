# Quickstart

[README](../README.md) · [Architecture](ARCHITECTURE.md) · [Protocol](PROTOCOL.md) · [Cost model](COST_MODEL.md) · [Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md)

## Build and run

Install Rust stable with edition 2024 support. From a checkout:

~~~sh
git clone https://github.com/shayen71421/eia.git
cd eia
cargo build --release --locked
target/release/eia --host 127.0.0.1 --port 6379 --metrics-port 9090 --eviction-policy gdsf --initial-freq 1
~~~

The executable serves RESP2 on 6379 and Prometheus text on 9090. Change both ports if occupied. <code>target/release/eia --help</code> shows the flags; the defaults are GDSF, 100,000 max entries, 67,108,864 logical bytes, and no millisecond-to-cost conversion. <code>--eviction-policy</code> accepts <code>gdsf</code>, <code>lru</code>, or opt-in <code>adaptive</code>. Adaptive requires <code>--initial-freq 1</code> and starts production on LRU.

## Send commands

With <code>redis-cli</code> installed, in another terminal:

~~~sh
redis-cli -p 6379 PING
redis-cli -p 6379 COST.CLASS.SET sql:heavy 2500
redis-cli -p 6379 SET report payload CLASS sql:heavy EX 60
redis-cli -p 6379 GET report
redis-cli -p 6379 COST.STATS
redis-cli -p 6379 COST.STATS CLASSES
redis-cli -p 6379 COST.STATS TOPKEYS 5
redis-cli -p 6379 INFO
curl -i http://127.0.0.1:9090/metrics
~~~

Class costs are snapshotted into entries on write. The GET is a cache hit after SET; <code>COST.STATS</code> is a bulk JSON reply with integer <code>*_micro_usd</code> fields and presentation strings/ratios. <code>INFO</code> includes the active policy; opt-in Adaptive adds switch and window-cost fields. The metrics listener serves only <code>GET /metrics</code>. See [protocol reply types](PROTOCOL.md) and [cost precedence](COST_MODEL.md).

To exercise a lease, use a key that has never been set:

~~~sh
redis-cli -p 6379 --raw CACHE.LEASE.ACQUIRE first-fill
~~~

A LEASE reply contains a token and timeout. Substitute that exact token below; do not type the placeholder literally:

~~~sh
redis-cli -p 6379 CACHE.LEASE.COMMIT first-fill TOKEN_FROM_ACQUIRE result COST_MICROUSD 800
redis-cli -p 6379 GET first-fill
~~~

A competing ACQUIRE before commit returns WAIT with a retry interval. A stale, expired, or invalidated token cannot commit. <code>DEL first-fill</code>, direct SET, nonpositive EXPIRE, and FLUSHDB invalidate active grants. <code>coalesced_waits</code> counts WAIT **replies**, including retries; the v1 <code>stampede_avoided_micro_usd</code> number is a retry-inclusive estimate, not measured prevented expenditure.

If <code>redis-cli</code> is unavailable, Python's standard library can send PING:

~~~sh
python3 -c 'import socket; s=socket.create_connection(("127.0.0.1",6379)); s.sendall(b"*1\r\n$4\r\nPING\r\n"); print(s.recv(1024).decode(),end=""); s.close()'
~~~

EIA is a command subset. It supports <code>SELECT 0</code> and QUIT, but unsupported Redis client handshake probes such as HELLO 3 receive <code>-ERR unknown command</code>. See the [full command table](PROTOCOL.md).

## Reproduce the included smoke benchmarks

These are **synthetic format checks**, not real production traffic or a policy ranking. Build release first; outputs below go under <code>/tmp</code>:

~~~sh
cargo build --release --locked
cargo bench --locked --bench trace_replay -- benches/sample_trace.csv 1024 hit
cargo bench --locked --bench trace_replay -- benches/sample_trace.csv 1024 cost
python3 scripts/bench/public_trace.py benches/twitter_sample_synthetic.csv --synthetic-smoke --output-dir /tmp/eia-trace-smoke
python3 scripts/bench/public_trace.py benches/wikimedia_sample_synthetic.tsv --format wikimedia-2019-text --ttfb-proxy --synthetic-smoke --output-dir /tmp/eia-wikimedia-smoke
~~~

The first trace mode reports hits and byte hits without dollar claims; the cost mode uses fixture assumptions. For an actual bounded public trace, acquisition, conversion, capacity ratios, and the latency-proxy caveat, follow [BENCHMARKS.md](BENCHMARKS.md). The manual [benchmark workflow](../.github/workflows/benchmarks.yml) is opt-in and runs on a shared VM.

## Verify a contribution

~~~sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
~~~

Read [CONTRIBUTING.md](../CONTRIBUTING.md) for server/CLI release builds, benchmark evidence, and the preserved [original specification](../SPEC.md).
