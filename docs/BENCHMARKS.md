# EIA benchmarks

[README](../README.md) · [Architecture](ARCHITECTURE.md) · [Quickstart](QUICKSTART.md) · [Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md) · [Contributing](../CONTRIBUTING.md) · [Original v1 spec](../SPEC.md)

## Four-track manual benchmark harness

The manual workflow separates four measurements. Trigger **Actions → Manual benchmarks → Run workflow** on the branch containing this harness. Default inputs: `rounds=5`, `raw_requests=20000` for P=1, `raw_requests_p16=200000` for P=16, `eviction_ops=20000`, `include_external=true`, `run_public_trace=false`, `real_trace_url=https://analytics.wikimedia.org/published/datasets/caching/2019/text/cache-t-15.gz`, `real_trace_format=wikimedia-2019-text`, `real_trace_max_ops=500000`. The runner is `ubuntu-24.04` with a 90-minute job limit. Artifacts contain per-run CSV, Markdown summaries, environment/tool versions, and logs; downloaded datasets and converted request rows stay out of the artifact. A failed public trace download/conversion is logged as **SKIPPED** without fabricating rows. GitHub-hosted VMs are shared; results are same-job snapshots, not dedicated bare-metal throughput claims.

The first Run #3 attempt stopped during the first raw warmup: Ubuntu's `redis-benchmark 7.0.15` rejected `--seed`, which the local 8.0.6 client supports. No timed raw sample was completed, so that attempt supplies no performance comparison. The runner now probes `--help`, omits `--seed` on older clients, and prints the RNG mode in the log.

Run #7 used `rounds=5`, `raw_requests=20000`, `raw_requests_p16=200000`, `eviction_ops=20000`, `include_external=true`, `run_public_trace=true`, `real_trace_format=wikimedia-2019-text`, `real_trace_url=https://analytics.wikimedia.org/published/datasets/caching/2019/text/cache-t-15.gz`, and `real_trace_max_ops=500000`. The workflow runs tiny synthetic Twitter and Wikimedia format checks separately. The real Wikimedia replay emits a hit-rate table plus a separate **TTFB latency-proxy sensitivity (not origin cost or USD)** table. The archive is removed from `/tmp` before the job ends.

Build once and run each track locally from the repository root:

```sh
cargo build --release --locked
python3 scripts/bench/raw_throughput.py --rounds 5 --clients 1,16,64 --pipelines 1,16 --requests 20000 --requests-p16 200000 --warmup-requests 1000 --servers eia-lru,eia-gdsf,eia-adaptive,redis,valkey,memcached --raw-csv /tmp/eia-raw.csv --summary-md /tmp/eia-raw.md
python3 scripts/bench/eviction_pressure.py --rounds 5 --ops 20000 --warmup-ops 2000 --keyspace 10000 --max-bytes 2097152 --servers eia-lru,eia-gdsf,eia-adaptive,redis,valkey,memcached --raw-csv /tmp/eia-pressure.csv --summary-md /tmp/eia-pressure.md
python3 scripts/bench/public_trace.py benches/twitter_sample_synthetic.csv --synthetic-smoke --output-dir /tmp/eia-trace-smoke
python3 scripts/bench/public_trace.py benches/wikimedia_sample_synthetic.tsv --format wikimedia-2019-text --ttfb-proxy --synthetic-smoke --output-dir /tmp/eia-wikimedia-smoke
python3 scripts/bench/stampede.py --rounds 5 --clients 16 --cycles 20 --fill-ms 10 --raw-csv /tmp/eia-stampede.csv --summary-md /tmp/eia-stampede.md
```

**Track 1:** `redis-benchmark` drives EIA/Redis/Valkey via RESP2, using its native event loop and separate GET and SET tests at pipeline depths 1 and 16. A compiled, buffered Rust client drives Memcached's ASCII protocol if installed. The tools/protocols and pipeline latency definitions differ: the Memcached fallback assigns batch-completion latency to each request. Report the tool next to each row; do not treat small cross-protocol differences as server rankings. CPU% is process CPU time divided by wall time, so multicore utilization may exceed 100%. `redis-benchmark` can print `WARNING: Could not fetch server CONFIG` for EIA's RESP2 subset while still returning valid CSV. The runner passes fixed `--seed 17` when the installed benchmark supports it (local 8.0.6), and logs that older versions use the tool's default random seed (Ubuntu runner 7.0.15). The latter keeps the keyspace and operation count fixed, but request-key order is not identical across samples. The 128-key/64-byte raw test fits within the 4 MiB cap and measures transport/command handling, **not eviction policy quality**. Each sample starts a fresh server; preload and warmup are excluded from timing. The exact nominal memory cap is passed to each server, but allocator/RSS accounting differs. No auth, TLS, or persistence is enabled; Redis/Valkey use `allkeys-lru`, Memcached uses its default policy.

**Track 2:** A deterministic synthetic Zipf α=1.1 read/fill trace has a 20% uniform cold tail, a halfway phase shift, 10,000 keys, and 64 B/16 KiB values under a 2 MiB nominal cap. A logical operation is GET, followed by SET on miss; its timed latency includes the fill SET. Warmup is excluded and stats are reset or differenced. The cost assumptions are **10,000 µUSD per 64 B object and 100 µUSD per 16 KiB object**; only EIA rows show their integer assumed recomputation cost, independently checked against `COST.STATS`. External rows report hit/byte-hit rate, eviction, RSS and timing, **no dollars**. Expirations are zero by design because this workload has no TTL. Redis/Valkey use `allkeys-lru`; Memcached uses its default slab policy. Nominal byte caps have different server accounting boundaries. The workload is synthetic and makes no production savings claim.

**Track 3:** [Twitter's cache-trace](https://github.com/twitter/cache-trace) describes seven headerless CSV columns: `timestamp` (seconds), anonymized key, key size, value size, client ID, operation, TTL. The released data/documentation carry [CC-BY-4.0](https://github.com/twitter/cache-trace/blob/master/LICENSE); attribute the source if publishing a result. `trace_adapter.py` streams plain CSV or `.zst` (`zstd` executable required), retains GET/GETS, logs kept/skipped counts, and emits the local trace schema. It also streams [Wikimedia's 2019 text `cache-t` archive](https://analytics.wikimedia.org/published/datasets/caching/2019/text/) from plain or `.gz` TSV: `relative_unix`, `hashed_host_path_query`, `response_size`, `time_firstbyte`. The converter accepts a header or no header, counts malformed/nonpositive rows, maps seconds to integer milliseconds, and adds `ENTRY_OVERHEAD=64` once to each unique object's working-set estimate. A separate optional TTFB sensitivity mode rounds seconds to integer microseconds in Python and labels the result **latency proxy, not origin recomputation cost or USD**; this archive has no hit/miss `X-Cache` flag. The default replay is hit/byte-hit rate only, across LRU, LFU, GDSF-f1, and Adaptive at 1%, 5%, and 10% of observed unique-key logical bytes. Tiny samples are marked format smoke tests. This is a **read-only projection**: Twitter SET/DELETE effects are skipped and every miss is filled. The bounded workflow download uses one connection per attempt, a descriptive User-Agent, 45-second read timeout, at most three attempts, and a 256 MiB archive cap; its metadata records URL, bytes, SHA-256, fetch time, and adapter counts. Run #6's real hit-rate results appear below; its TTFB proxy mode was not enabled. Example with locally obtained, unbundled trace segments:

```sh
python3 scripts/bench/trace_adapter.py /path/to/cluster52.0.zst /tmp/eia-twitter.csv --max-ops 500000 --stats-json /tmp/eia-twitter-stats.json
python3 scripts/bench/public_trace.py /path/to/cluster52.0.zst --max-ops 500000 --output-dir /tmp/eia-twitter-results
python3 scripts/bench/public_trace.py /path/to/cache-t-15.gz --format wikimedia-2019-text --max-ops 500000 --output-dir /tmp/eia-wikimedia-results
# Optional proxy sensitivity, reported in integer TTFB microseconds, never USD:
python3 scripts/bench/public_trace.py /path/to/cache-t-15.gz --format wikimedia-2019-text --ttfb-proxy --max-ops 500000 --output-dir /tmp/eia-wikimedia-proxy
```

**Track 4:** Each EIA-only burst first runs an uncoalesced concurrent GET→10 ms simulated fill→SET baseline, deletes the key, then runs concurrent `CACHE.LEASE.ACQUIRE`→`WAIT`/retry or `LEASE`→10 ms fill→`COMMIT`. It records actual baseline/lease fills, their difference, unique waited requests, WAIT reply count, `contended_lease_commits`, end-to-end p50/p95/p99, and checks that `CACHE.LEASE.STATUS` has no active lease after every cycle. **`stampede_avoided_micro_usd` is a retry-inclusive WAIT-reply-weighted estimate, not measured prevented fill expenditure.** The additive `contended_lease_commits` counter counts committed lease epochs with at least one WAIT, not clients or prevented fills. Financial lease accounting remains separate from eviction savings. The fill delay occurs in clients, outside the server mutex. There is no equivalent fencing lease in Redis/Valkey/Memcached, so no external lease row is made.

In [successful manual Run #4](https://github.com/shayen71421/eia/actions/runs/52050618549), each of five controlled rounds used 20 bursts × 16 clients at an assumed 10,000 µUSD per fill. The measured baseline-minus-lease fill difference is shown **side by side** with the preserved v1 WAIT-weighted counter; these are distinct quantities, and neither establishes realized cash savings. The new `contended_lease_commits` field did not exist in that run and is not retroactively reported.

| EIA policy | Actual baseline fills | Actual lease fills | Fewer actual fills | Assumed cost of that difference | Median WAIT replies | Median v1 `stampede_avoided_micro_usd` |
|---|---:|---:|---:|---:|---:|---:|
| LRU | 320 | 20 | 300 | 3,000,000 µUSD | 2,240 | 22,400,000 µUSD |
| GDSF | 320 | 20 | 300 | 3,000,000 µUSD | 2,234 | 22,340,000 µUSD |
| Adaptive | 320 | 20 | 300 | 3,000,000 µUSD | 2,245 | 22,450,000 µUSD |

### Verified Run #5, before reply batching

The [successful Run #5 artifact](https://github.com/shayen71421/eia/actions/runs/52101426666) contains 360 raw throughput rows, 30 synthetic eviction rows, and 15 lease rows (five runs per configuration). Its GitHub runner was a 4-vCPU Intel Xeon 6973P-C VM; Run #4 used a 4-vCPU AMD EPYC 7763 VM. Cross-run throughput differences therefore cannot be assigned solely to a code change. Run #5 had `TCP_NODELAY` but still wrote each RESP reply separately. The numbers below are medians across five raw samples in operations/second.

| GET clients / pipeline | EIA LRU | EIA GDSF | EIA Adaptive | Redis | Valkey |
|---|---:|---:|---:|---:|---:|
| 1 / 16 | 139,111 | 128,410 | 113,818 | 263,579 | 278,222 |
| 64 / 1 | 135,135 | 135,135 | 108,696 | 147,059 | 151,515 |
| 64 / 16 | 277,944 | 278,000 | 111,111 | 1,669,333 | 1,669,333 |

At 64 clients and P=16, SET medians were 185,370 LRU, 172,586 GDSF, 84,881 Adaptive, and 1,252,000 for each Redis and Valkey. Adaptive remains a negative throughput result: it barely benefits from pipelining in this sample. EIA also still trails Redis/Valkey at P=16. This is the motivation for the separate read-only adaptive hot-path inspection; it is not a claim that one specific operation has been isolated by profiling.

Run #5's synthetic eviction trace produced the same EIA economics across all five runs: LRU 10,349 hits / 9,651 misses, 9,661 evictions, 49,207,800 assumed µUSD; GDSF 12,974 / 7,026, 4,640 evictions, 24,531,900 assumed µUSD; Adaptive 12,784 / 7,216, 4,633 evictions, 26,521,000 assumed µUSD. Median throughput was 19,408 / 20,722 / 19,938 ops/s respectively. Different server memory accounting prevents a like-for-like hit-rate ranking against Redis/Valkey/Memcached at the same nominal cap.

| Run #5 lease policy | Baseline fills | Leased fills | Fewer measured fills | Assumed cost of difference | Median WAIT replies | Median v1 WAIT-weighted µUSD |
|---|---:|---:|---:|---:|---:|---:|
| LRU | 320 | 20 | 300 | 3,000,000 | 2,274 | 22,740,000 |
| GDSF | 320 | 20 | 300 | 3,000,000 | 2,274 | 22,740,000 |
| Adaptive | 320 | 20 | 300 | 3,000,000 | 2,288 | 22,880,000 |

The Run #5 CSV did not collect `contended_lease_commits`, although the server already exposed it. The updated Track 4 collector adds it to future rows. Run #5's Track 3 was a three-read **synthetic format smoke**, not a real public trace.

### Run #6 · 2026-12-27

The supplied Run #6 artifact contains 360 raw rows, 30 synthetic eviction rows, 15 lease rows, and 12 real-trace hit-rate rows. All raw/eviction/lease configurations have five rounds. Its 4-vCPU GitHub runner used an Intel Xeon 6975P-C, while Run #5 used a Xeon 6973P-C. Run #6 used 20,000 timed requests per raw sample, versus 5,000 in Run #5. These different CPUs and sample lengths prevent a controlled cross-run speedup claim. At high throughput, 20,000 requests still quantize into integer-millisecond completion times: 20,000 / 0.011 seconds = 1,818,182 ops/s for Redis and Valkey at 64 clients, P=16. Run #7 raises P=16 to 200,000 timed requests; P=1 remains 20,000.

Raw GET medians below are ops/s over five runs. The raw 128-key/64-byte set fits within the 4 MiB cap, so these measure transport and command handling rather than eviction quality.

| Clients / pipeline | EIA LRU | EIA GDSF | EIA Adaptive | Redis | Valkey |
|---|---:|---:|---:|---:|---:|
| 1 / 16 | 416,667 | 487,805 | 243,902 | 384,615 | 384,615 |
| 64 / 1 | 152,672 | 151,515 | 152,672 | 162,602 | 162,602 |
| 64 / 16 | 400,000 | 357,143 | 153,846 | 1,818,182 | 1,818,182 |

At 64 clients and P=16, median SET throughput was 270,270 ops/s for LRU and GDSF, 131,579 for Adaptive, 1,538,462 for Redis, and 1,666,667 for Valkey. Adaptive gained almost no GET throughput from P=1 to P=16 at 64 clients; the direct EIA policies did. Redis/Valkey still led EIA by roughly 4.5–5.1× on the pipelined 64-client GET comparison within this job. A single job on a shared VM is not a dedicated-host guarantee.

**Real Wikimedia hit-rate replay.** The public `cache-t-15.gz` archive was 100,435,054 compressed bytes (SHA-256 `925acb45f3656ab001566c85077f77d11b8be0990a963928cc1d72cb60f0dd60`), fetched 2026-12-27 14:12:19 UTC. The first 500,000 request rows contained 273,221 unique keys and 7,764,618,608 logical working-set bytes (including EIA's 64-byte entry estimate once per key). The cold-start read-only projection fills every miss; it does not know the original cache's `X-Cache` hit/miss state or origin recomputation cost. All rows had zero expirations. These are **hit/byte-hit rates only; no USD savings are inferred**.

| Byte cap | Policy | Hits / misses | Hit rate | Byte-hit rate | Evictions |
|---|---|---:|---:|---:|---:|
| 1% · 77,646,186 B | LRU / GDSF-f1 / Adaptive | 36,411 / 463,589 | 7.282% | 8.219% | 461,298 |
| 1% · 77,646,186 B | LFU | 48,353 / 451,647 | 9.671% | 11.884% | 449,728 |
| 5% · 388,230,930 B | LRU / GDSF-f1 / Adaptive | 85,006 / 414,994 | 17.001% | 20.575% | 403,609 |
| 5% · 388,230,930 B | LFU | 100,642 / 399,358 | 20.128% | 25.798% | 388,729 |
| 10% · 776,461,860 B | LRU / GDSF-f1 / Adaptive | 116,928 / 383,072 | 23.386% | 28.704% | 359,159 |
| 10% · 776,461,860 B | LFU | 134,432 / 365,568 | 26.886% | 33.907% | 343,523 |

This match is expected for **unpriced** traffic. The v1 cost model resolves absent cost inputs to `0 micro_usd` (original `SPEC.md` §7); GDSF's frequency × cost term is then zero and equal-priority entries use recency tie-breaking. Adaptive is a later, strictly **cost-only** extension: its window comparison does not switch when current production cost is zero. We do not assign a made-up `1 µUSD` to Wikimedia requests. LFU's higher hit rate on this read-only slice is a real negative result for staying on LRU here, not evidence about unknown monetary cost. The Run #6 workflow did **not** run the separate TTFB proxy table; Run #7 ran it for Wikimedia, labeled as latency sensitivity rather than origin cost or USD.

**Synthetic assumed-cost eviction pressure.** Each policy saw the same 20,000-operation Zipf/phase-shift trace under a nominal 2 MiB cap. EIA assumed 10,000 µUSD for 64-byte objects and 100 µUSD for 16 KiB objects; external server costs remain `NA`.

| Server | Median ops/s | Hits / misses | Hit rate | Evictions | Assumed cost µUSD | RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| EIA LRU | 26,799 | 10,349 / 9,651 | 51.7% | 9,661 | 49,207,800 | 9.13 |
| EIA GDSF | 28,972 | 12,974 / 7,026 | 64.9% | 4,640 | 24,531,900 | 10.24 |
| EIA Adaptive | 23,397 | 12,784 / 7,216 | 63.9% | 4,633 | 26,521,000 | 12.18 |
| Redis | 23,531 | 7,523 / 12,477 | 37.6% | 12,451 | NA | 14.42 |
| Valkey | 27,502 | 7,452 / 12,548 | 37.3% | 12,557 | NA | 14.54 |
| Memcached | 29,473 | 12,396 / 7,604 | 62.0% | 5,197 | NA | 7.45 |

Memcached's median throughput exceeded all EIA rows in this run. It uses ASCII rather than RESP2 and slab accounting rather than EIA's logical byte cap; Redis and Valkey also use different memory accounting. Those external hit rates are not a policy comparison under identical effective resident memory.

**EIA-only lease lifecycle.** At the assumed 10,000 µUSD per fill, each policy measured 320 uncoalesced baseline fills and 20 leased fills, or 300 fewer actual fills (= 3,000,000 assumed µUSD). The v1 `stampede_avoided_micro_usd` remains a retry-inclusive **WAIT-reply-weighted estimate**, not the measured cost difference.

| Policy | Baseline / leased fills | Fewer fills | Contended commits | Median WAIT replies | Median v1 weighted µUSD | Stale errors / leftover leases |
|---|---:|---:|---:|---:|---:|---:|
| LRU | 320 / 20 | 300 | 20 | 2,348 | 23,480,000 | 0 / 0 |
| GDSF | 320 / 20 | 300 | 20 | 2,351 | 23,510,000 | 0 / 0 |
| Adaptive | 320 / 20 | 300 | 20 | 2,327 | 23,270,000 | 0 / 0 |

### Run #7 · 2026-12-27

The supplied artifact has five rounds each of 360 raw, 30 synthetic eviction, and 15 lease rows, plus both real Wikimedia replay modes. The GitHub VM had four Intel Xeon 6975P-C vCPUs. P=16 samples now use **200,000 timed requests** while P=1 remains at 20,000; the longer sample reduces the relative impact of `redis-benchmark`'s integer-millisecond timing steps. These are shared-VM snapshots, so even with the same reported CPU model as Run #6, cross-run changes are not isolated speedups.

| 64-client raw GET, P=16 | Median ops/s over 5 runs |
|---|---:|
| EIA LRU | 414,079 |
| EIA GDSF | 374,532 |
| EIA Adaptive | 149,031 |
| Memcached | 676,977 |
| Valkey | 1,834,862 |
| Redis | 1,869,159 |

Adaptive remains slower than direct LRU and GDSF. Redis/Valkey remained roughly 4.5–5× faster than direct EIA policies on this saturated pipelined GET case. Memcached uses a separate native ASCII client, so its latency and throughput are not a direct RESP2 comparison.

The **500,000-request real Wikimedia hit-rate replay** reproduced Run #6 exactly, using the same archive SHA-256 (`925acb45f3656ab001566c85077f77d11b8be0990a963928cc1d72cb60f0dd60`). At the 10% byte cap, LFU reached **26.886%** hit rate versus **23.386%** for LRU, GDSF-f1, and cost-only Adaptive. The cost-only rule above still applies; no unit-cost fallback was added.

The separate **TTFB latency-proxy sensitivity** replay used integer microseconds derived from `time_firstbyte`. At the 10% byte cap:

| Policy | Hits | TTFB proxy µs on misses | Proxy reduction vs LRU | Hit-count change vs LRU |
|---|---:|---:|---:|---:|
| LRU | 116,928 | 43,095,381,875 | baseline | baseline |
| LFU | 134,432 | 42,900,250,889 | 0.5% | +15.0% |
| GDSF-f1 | 55,766 | 40,331,748,234 | 6.4% | −52.3% |
| Adaptive | 63,910 | 40,719,012,845 | 5.5% | −45.3% |

GDSF-f1 and Adaptive lower this proxy sum while losing many hits. **TTFB is response latency, not verified origin recomputation cost or USD; the source has no `X-Cache` hit/miss flags.** These proxy sums are not monetary savings. The hit-rate replay and TTFB sensitivity replay are separate experiments with different scoring inputs.

On the **synthetic assumed-cost** eviction trace, Memcached had the highest median throughput at **36,257 ops/s**; EIA LRU, GDSF, and Adaptive recorded **28,271**, **26,512**, and **28,057 ops/s**. EIA's estimated costs remained **49,207,800**, **24,531,900**, and **26,521,000 µUSD** respectively. Memcached's ASCII protocol and slab memory accounting differ from EIA's RESP2/logical cap; no cost is invented for it.

Every lease policy recorded **320 actual baseline fills, 20 leased fills, 300 fewer measured fills** (3,000,000 µUSD at the explicitly assumed 10,000 µUSD/fill), **20 contended lease commits**, zero stale-token errors, and zero leftover leases. Median WAIT replies were **2,335 LRU**, **2,342 GDSF**, and **2,352 Adaptive**; the corresponding v1 retry-inclusive WAIT-reply-weighted estimates were **23,350,000**, **23,420,000**, and **23,520,000 µUSD**. Those v1 counters are distinct from the measured fill difference.

### Two completed CI snapshots: Run #7 Xeon and 2026-12-27 AMD EPYC 9V74

The later artifact does not contain a workflow run number, so it is identified here by date and CPU. Both jobs used four vCPUs, five runs per configuration, and 200,000 timed requests per P=16 raw sample. They ran on different shared VM CPU models; **differences between jobs do not prove a code speedup**. The within-job comparisons below use median ops/s for 64-client GET at P=16.

| Server | Run #7 · Intel Xeon 6975P-C | 2026-12-27 · AMD EPYC 9V74 |
|---|---:|---:|
| EIA LRU | 414,079 | 589,970 |
| EIA GDSF | 374,532 | 571,429 |
| EIA Adaptive | 149,031 | 243,013 |
| Memcached | 676,977 | 304,829 |
| Valkey | 1,834,862 | 1,324,503 |
| Redis | 1,869,159 | 1,333,333 |

Within the Xeon job, Redis/LRU was **4.51×** and LRU/Adaptive **2.78×**; within the AMD job, those ratios were **2.26×** and **2.43×**. Memcached used a separate native ASCII client and different memory accounting, so its row is not a direct RESP2 comparison.

The synthetic **assumed-cost** eviction trace reproduced the same effectiveness in both artifacts: GDSF had **64.9% hits / 24,531,900 µUSD** estimated recomputation versus LRU's **51.7% / 49,207,800 µUSD**, a **50.1%** lower assumed cost. Memcached's median throughput was **36,257 ops/s** on Xeon and **22,720 ops/s** on AMD; its monetary cost is unknown. Different accounting boundaries limit external hit-rate comparisons.

The 500,000-request Wikimedia 2019 `cache-t-15.gz` hit-rate replay also reproduced the same 10% byte-cap result: **LFU 26.886%**, versus **23.386%** for LRU, GDSF-f1, and cost-only Adaptive. The separate TTFB sensitivity replay reproduced the Run #7 10% figures:

| Policy | Hits | TTFB proxy µs on misses |
|---|---:|---:|
| LRU | 116,928 | 43,095,381,875 |
| LFU | 134,432 | 42,900,250,889 |
| GDSF-f1 | 55,766 | 40,331,748,234 |
| Adaptive | 63,910 | 40,719,012,845 |

GDSF-f1 lowered the proxy sum by **6.4%** and Adaptive by **5.5%** against LRU, while losing **52.3%** and **45.3%** of its hits, respectively. TTFB has no `X-Cache` hit/miss flags here: it is **not verified origin recomputation cost or USD**.

Both jobs measured **320 baseline fills versus 20 leased fills**, or **300 fewer actual fills** (3,000,000 µUSD at the synthetic assumption of 10,000 µUSD/fill), **20 contended commits**, zero stale-token errors, and zero leftover leases. The Xeon job's retry-inclusive v1 WAIT-weighted counter was 23,350,000–23,520,000 µUSD across policies; the AMD job's was 23,120,000–23,390,000 µUSD. Those counters are estimates weighted by WAIT replies, **separate from the measured fill difference**.

### Same-machine hot-path probe after Run #6

On a local Intel i3-1215U (8 logical CPUs), a temporary `/tmp` Rust release harness measured five rounds of 200,000 **100%-hit GETs** or 200,000 overwrites across 128 resident 64-byte values with zero cost and no TTL. Every case ended with 128 entries, 17,280 logical bytes, and zero evictions. The table gives medians in ns/op; direct `Cache` includes a production policy index, while `ServerState` also includes Shadow LRU and, for Adaptive, three candidate indexes. The state-mutex column takes and releases the mutex for every command; these are uncontended single-thread measurements, not a decomposition of 64-client lock waits.

| Policy | Direct Cache GET | ServerState GET, no mutex | ServerState GET + mutex | Direct Cache SET | ServerState SET, no mutex | ServerState SET + mutex |
|---|---:|---:|---:|---:|---:|---:|
| LRU | 179 | 332 | 371 | 343 | 591 | 591 |
| GDSF | 198 | 427 | 430 | 366 | 630 | 688 |
| Adaptive | 190 | 1,097 | 1,023 | 373 | 1,416 | 1,331 |

The separately timed `AdaptiveController::record_read` path (three candidate updates) took a 534 ns/op median; Shadow LRU `access` took 137 ns/op; uncontended mutex lock/unlock alone took 13 ns/op. These independent figures are **not additive**, and laptop scheduling caused variation between rounds. They do support the candidate-index work as the largest measured Adaptive-specific read cost; no profiler-level call tree was available. A policy-index rewrite or multi-command single-lock dispatch was not attempted.

A separate five-round, 200,000-request `redis-benchmark -P 16` local probe used one preloaded hot key and confirmed 200,000 hits / zero misses in every sample. The resulting min / median / max ops/s show high laptop variation, but Adaptive remained slower at 64 clients:

| Clients | LRU | GDSF | Adaptive |
|---:|---:|---:|---:|
| 1 | 222,965 / 311,042 / 557,103 | 228,050 / 450,450 / 574,713 | 179,533 / 327,869 / 401,606 |
| 64 | 313,480 / 507,614 / 524,934 | 302,572 / 478,469 / 500,000 | 161,031 / 277,778 / 303,951 |

`perf` and `cargo-flamegraph` were not installed locally. The probe does not isolate why EIA's entire network/protocol path trails Redis/Valkey on the GitHub VM; it identifies a measurable Adaptive candidate-update cost and a much smaller **uncontended** lock cost. Contended lock acquisition, RESP parsing/encoding, Tokio scheduling, and socket writes remain separate profiling targets.

### Follow-up candidate-lookup A/B (not retained)

On the same local i3-1215U, we temporarily removed redundant Adaptive candidate hash lookups by reusing the hit mask from `record_observation` and checking expiry within `Candidate::access`'s mutable lookup. Five rounds alternated **before/after binaries** and rotated LRU/GDSF/Adaptive order. Each sample used a fresh server, one preloaded hot key, 200,000 timed GETs, and a 4 MiB cap. Every sample returned **200,000 hits, zero misses, and zero production cost**; no eviction was possible with one resident key. Values are min / median / max ops/s, not cross-run GitHub figures.

| Clients / pipeline | Policy | Before | Candidate lookup experiment |
|---|---|---:|---:|
| 1 / 16 | LRU | 337,268 / 431,965 / 506,329 | 277,778 / 483,092 / 514,139 |
| 1 / 16 | GDSF | 228,050 / 429,185 / 502,513 | 261,438 / 400,000 / 501,253 |
| 1 / 16 | Adaptive | 183,824 / 289,436 / 365,631 | 229,358 / 316,456 / 376,648 |
| 64 / 1 | LRU | 94,295 / 113,122 / 139,373 | 67,935 / 112,045 / 129,534 |
| 64 / 1 | GDSF | 69,252 / 109,349 / 133,067 | 116,822 / 119,689 / 135,777 |
| 64 / 1 | Adaptive | 71,225 / 106,270 / 123,533 | 65,552 / 93,853 / 134,138 |
| 64 / 16 | LRU | 347,826 / 406,504 / 498,753 | 383,877 / 402,414 / 514,139 |
| 64 / 16 | GDSF | 288,600 / 361,011 / 511,509 | 227,273 / 388,350 / 481,928 |
| 64 / 16 | Adaptive | 184,162 / 201,613 / 281,690 | 180,343 / 198,216 / 323,102 |

The Adaptive 64-client P=16 median was slightly lower after the experiment, and sample ranges overlapped widely. Independent in-process medians also varied rather than showing a stable gain (Adaptive `ServerState` GET + uncontended mutex: 1,114 ns/op before, 1,292 after). The source experiment was **reverted**; this table documents a negative optimization result, not a shipped speedup. Candidate `HashMap`/`BTreeSet` updates remain a profiling target, and a larger policy-index rewrite or single-lock pipeline dispatch needs separate semantic tests and A/B evidence.

### Post-v0.2.0 LRU slot-index experiment (not retained)

On the local i3-1215U, an experimental slot-backed doubly linked LRU index reused resident slots on hits and removed the common-case `BTreeSet` remove/reinsert. It preserved `(sequence, key)` ordering for equal and out-of-order IDs. Two differential tests against the original `BTreeSet` model passed, as did the existing suite. The 20,000-operation synthetic eviction CSV matched exactly on hits, misses, byte-hit rate, evictions, expirations, and integer assumed cost. Both synthetic Wikimedia fixture replays (hit-rate and TTFB proxy) produced identical summary CSV files. The fixture has seven kept reads and is a format/equivalence smoke test, not policy evidence.

Five release-mode in-process samples per case used 200,000 operations and 128 resident 64-byte values. The figures below are min / median / max ns/op; samples were collected in two sequential blocks, so machine drift is possible.

| Path | Original | Slot-index experiment |
|---|---:|---:|
| LRU state GET | 323 / 333 / 387 | 341 / 350 / 383 |
| GDSF state GET | 348 / 365 / 399 | 440 / 460 / 626 |
| Adaptive state GET | 932 / 1,009 / 1,086 | 1,241 / 1,458 / 1,624 |
| Adaptive three-candidate read | 546 / 579 / 613 | 681 / 698 / 764 |
| LRU state SET | 514 / 522 / 545 | 570 / 577 / 604 |
| GDSF state SET | 535 / 541 / 558 | 862 / 991 / 1,041 |
| Adaptive state SET | 1,380 / 1,404 / 1,459 | 1,661 / 1,924 / 2,415 |

The matching `redis-benchmark` probe used five policy-rotated rounds per build, 200,000 requests/sample, one 128-key 64-byte working set, and the same 4 MiB cap. It tested GET with these min / median / max ops/s:

| Clients / pipeline | Policy | Original | Slot-index experiment |
|---|---|---:|---:|
| 1 / 16 | LRU | 308,166 / 370,370 / 414,938 | 286,123 / 374,532 / 518,135 |
| 1 / 16 | GDSF | 297,177 / 404,040 / 445,434 | 181,324 / 421,053 / 453,515 |
| 1 / 16 | Adaptive | 195,503 / 258,732 / 301,205 | 167,224 / 211,193 / 304,414 |
| 64 / 1 | LRU | 66,600 / 113,507 / 141,143 | 68,681 / 107,585 / 139,665 |
| 64 / 1 | GDSF | 73,992 / 103,306 / 143,988 | 54,795 / 95,057 / 152,439 |
| 64 / 1 | Adaptive | 69,276 / 92,293 / 101,368 | 57,013 / 111,483 / 131,926 |
| 64 / 16 | LRU | 297,619 / 373,134 / 404,040 | 264,550 / 371,058 / 459,770 |
| 64 / 16 | GDSF | 281,294 / 346,021 / 408,998 | 230,947 / 354,610 / 393,701 |
| 64 / 16 | Adaptive | 137,363 / 193,986 / 227,015 | 148,699 / 184,332 / 245,098 |

The Adaptive 64-client P=16 median declined, while wide ranges overlapped; even unchanged GDSF slowed in the sequential in-process blocks. There was **no clear, repeatable speedup**, so the code change and its differential tests were reverted. The result leaves candidate index churn as a plausible cost, not a proven remedy. A follow-up should isolate one candidate's index cost with alternating builds on a stable host before replacing LFU/GDSF structures. Per-command lock, RESP parsing/encoding, and socket work remain separate explanations for the Redis/Valkey throughput gap.

### Local reply-batching isolation for Run #6 preparation

On Kali Linux 7.2.15, Intel Core i3-1215U (8 logical CPUs), `rustc 1.100.1` and `redis-benchmark 8.0.6`, we compared the same release binary configuration before and after **reply batching only**, with `TCP_NODELAY` enabled in both. Each row used three fresh-server samples of 200,000 requests, the same 4 MiB cap, and `redis-benchmark -t get|set --csv`. The values are min / median / max ops/s; this is a local comparison, not GitHub runner data.

| Workload | Before batching | Reply batching (64 KiB cap) |
|---|---:|---:|
| GET, 1 client, P=16 | 288,184 / 299,850 / 315,956 | 664,452 / 819,672 / 934,579 |
| SET, 1 client, P=16 | 232,288 / 236,128 / 249,688 | 581,395 / 626,959 / 647,249 |
| GET, 64 clients, P=16 | 625,000 / 628,931 / 740,741 | 947,867 / 980,392 / 985,222 |
| GET, 1 client, P=1 | 91,954 / 92,166 / 98,474 | 89,928 / 89,969 / 92,678 |

The P=1 samples slightly favored the original path, so batching is a pipelined-throughput improvement, not a universal latency win. No multi-command single-lock dispatch was implemented or measured. A separate same-machine `TCP_NODELAY` A/B earlier measured 360 → 168,000 GET P=16 ops/s; that isolates the prior Nagle/delayed-ACK stall from the later batching effect. The earlier 5,000-request disconnect could not be reproduced with the preserved pre-batching code or the bounded batching change: GET and SET at 5,000 and 50,000 requests, 1 and 64 clients, P=16 all completed with exit 0. The client emitted only `WARNING: Could not fetch server CONFIG` for EIA's RESP2 subset. A 5,000-reply mixed error/OK/partial-QUIT integration test now verifies reply order and flush-before-close. This evidence does not establish the exact cause of the earlier one-off disconnect.

Historical local smoke checks confirmed all four tracks run. With 300 timed synthetic eviction-pressure requests, 64 KiB EIA caps produced 245 LRU, 114 GDSF, and 245 Adaptive evictions (one run only; not a comparative result). A separate 20,000-request EIA-only check at the default 2 MiB cap produced 9,661 LRU, 4,640 GDSF, and 4,633 Adaptive evictions; this confirms sustained pressure. The early tiny pipelined raw smoke showed EIA P=16 throughput far below P=1; the later same-machine `TCP_NODELAY` A/B and reply-batching isolation above address that observation. These local smoke values are not GitHub Run #3 measurements.

## Interleaved manual benchmark workflow

Historical Run #2 used the previous Python TCP runner and the inputs `rounds=5`, `ops_per_client=500`, `clients=1,4,8,16,32,64`, `include_external=true`. Its [successful artifact](https://github.com/shayen71421/eia/actions/runs/51986867941) contains all 630 rows across five rounds. This 128-key/64-byte workload fit inside the 4 MiB cap and did not establish eviction-policy quality. The current Run #3 inputs and commands are documented above. GitHub-hosted runners are shared VMs: comparisons within one job are useful snapshots, not dedicated bare-metal throughput claims.

Historical Run #2 reproduction (Python client; the current four-track harness is above):

```sh
cargo build --release --locked
python3 scripts/bench/tcp_compare.py --rounds 5 --ops-per-client 500 --warmup-ops 50 --cooldown-s 2 --clients 1,4,8,16,32,64 --servers eia-lru,eia-gdsf,eia-adaptive,redis,valkey,memcached --raw-csv /tmp/eia-raw.csv --summary-md /tmp/eia-summary.md
```

The runner skips requested external binaries it cannot find and logs each reason. `--cpu-set 0,2` pins the runner and its server children using Linux affinity and `taskset`; omit it for ordinary unpinned runs. Each round rotates server order, records every individual run in the raw CSV, and reports min/median/max throughput plus median latency percentiles and RSS separately for GET/SET mixes and EIA-only lease WAIT. Clients connect and warm up before the throughput timer starts. One request is outstanding per client; RESP2 is used for EIA/Redis/Valkey and ASCII for Memcached. Memory caps remain nominal because the servers account for overhead differently.

Verified local smoke command (2 rounds, 50 timed operations/client, 5 warmup operations/client, 1 and 4 clients):

```sh
python3 scripts/bench/tcp_compare.py --rounds 2 --ops-per-client 50 --warmup-ops 5 --cooldown-s 0 --clients 1,4 --servers eia-lru,eia-gdsf,eia-adaptive --raw-csv /tmp/eia-bench-smoke-raw.csv --summary-md /tmp/eia-bench-smoke-summary.md
```

It produced 48 individual raw rows and two Markdown tables; the first round began `eia-lru, eia-gdsf, eia-adaptive` and the second rotated to `eia-gdsf, eia-adaptive, eia-lru`. This smoke validates execution and ordering, not a performance ranking.


The first manual Actions attempt (run `51985429154`) stopped at the first Memcached warmup. Its uploaded artifact contains five completed 1-client read95 rows (EIA LRU/GDSF/Adaptive, Redis, Valkey), not a complete comparison. The Memcached adapter sent Python's text representation of a bytes value while declaring the raw payload length. The runner now sends raw bytes and reports the worker exception if warmup breaks the client barrier. Those five partial rows are excluded from comparison tables.

## Trace replay and TCP contention · 2026-12-26

This section measures a **synthetic smoke fixture**, not public or production traffic. It adds a reader so public traces can be supplied later without bundling datasets or inventing costs. The fixture is `benches/sample_trace.csv`. Reproduce from the repository root:

```sh
cargo bench --locked --bench trace_replay -- benches/sample_trace.csv 1024 hit
cargo bench --locked --bench trace_replay -- benches/sample_trace.csv 1024 cost
cargo build --release --locked
# Historical 2026-12-26 run used the original sequential runner; raw output is preserved below.
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CSV trace header: `timestamp_ms,key,value_bytes,cost_micro_usd_optional,ttl_s_optional`. Timestamps must be nondecreasing. Keys are UTF-8 tokens without commas; percent-encode commas/newlines in public datasets before conversion. `value_bytes` is the logical value length; the reader generates zero-filled values and uses no original value bytes. A converter should map a public trace's request timestamp, key and object size to these columns. Repeated rows model reads followed by fill on a miss. TTL begins at that fill. All four policies get the same rows, byte cap, cold start and deterministic lease seed. Capacity includes EIA's single `ENTRY_OVERHEAD` estimate per resident entry. No real trace was supplied for this run.

`hit` mode reports hits, byte hits, evictions and expirations; cost output is `NA`. `cost` mode requires every row's measured cost or an explicit fourth `ASSUMED_COST_MICROUSD` argument. An assumption is synthetic proxy pricing and must be disclosed. Cost accumulation is integer `u128` with saturating addition. `cost` totals represent estimated recomputation on misses; lease stampede savings are outside this trace replay. Percentages use floating point only for presentation.

Smoke trace (`6` rows, `1024` logical bytes): all policies produced 2 hits, 4 misses, 33.333% hit rate, 42.857% byte hit rate, 0 evictions, 1 expiration and 307 production logical bytes. `hit` mode printed `NA`; `cost` mode printed **1,101 µUSD** for each policy. This tiny fixture cannot distinguish policy quality.

Historical TCP runner (before interleaving): `scripts/bench/tcp_compare.py` uses Python stdlib sockets and one outstanding request per connection (pipeline depth 1). It checks for installed `redis-server`, `valkey-server` and `memcached`, starts each found server with persistence disabled where applicable, a loopback listener, and the same nominal `--max-bytes`/`maxmemory` cap. EIA runs LRU, GDSF and Adaptive; its CLI has no standalone LFU mode, so LFU appears in trace replay only. The runner uses 64-byte values, 128 keys, a short warmup, 1/4/8/16/32/64 clients, 95/50/10% GET mixes, and an EIA-only `CACHE.LEASE.ACQUIRE` WAIT workload. The latter has no equivalent fencing lease in the baselines. Each row has 3 runs of 30 operations per client. Throughput is measured over all client operations; latency percentiles are across those operations, with median across runs shown. RSS is read from `/proc/<pid>/status` (`VmRSS` at run end and process `VmHWM` peak). The runner terminates every process in a `finally` block and uses dynamically chosen loopback ports. Redis/Valkey maxmemory and Memcached's `-m` are *nominal* caps with different metadata/RSS definitions from EIA's logical byte cap, so memory comparisons need that caveat.

Host: Kali GNU/Linux Rolling 2026.3, Linux 7.2.15+kali-amd64, Intel Core i3-1215U, 8 logical CPUs, 7.5 GiB RAM, `rustc 1.100.1 (20ddd0171 2026-11-25)`, Python 3 installed. `redis-benchmark 8.0.6` is installed. `redis-server`, `valkey-server`, `memcached`, `dragonfly`, `memtier_benchmark` and `hyperfine` were **not installed**; there are therefore no external-server measurements. No public trace was measured.

Full raw results from this executed run: [`benches/results/2026-12-26-tcp.csv`](../benches/results/2026-12-26-tcp.csv). Selected rows below retain all negative results and show variation; timings are short and noisy.

| Policy | Mix | Clients | ops/s min / median / max | p50 / p95 / p99 µs (median run values) | Steady / peak RSS MiB |
|---|---|---:|---:|---:|---:|
| lru | read95 | 1 | 13579 / 13735 / 22955 | 41.7 / 114.8 / 129.0 | 4.55 / 4.56 |
| lru | read95 | 16 | 8359 / 9030 / 9933 | 1361.9 / 3929.4 / 5272.1 | 5.02 / 5.05 |
| lru | read95 | 64 | 9993 / 15180 / 15185 | 3497.3 / 7410.7 / 10093.9 | 5.54 / 5.59 |
| lru | balanced | 1 | 15928 / 18284 / 19081 | 44.8 / 56.4 / 123.9 | 5.59 / 5.59 |
| lru | balanced | 16 | 18394 / 21027 / 22024 | 641.7 / 1251.9 / 1681.4 | 5.59 / 5.59 |
| lru | balanced | 64 | 19417 / 19532 / 19633 | 2757.5 / 5632.0 / 7162.3 | 5.65 / 5.67 |
| lru | write90 | 1 | 19368 / 20370 / 21181 | 41.1 / 49.7 / 53.1 | 5.67 / 5.67 |
| lru | write90 | 16 | 19113 / 19603 / 20329 | 713.1 / 1388.3 / 1816.8 | 5.67 / 5.67 |
| lru | write90 | 64 | 19101 / 20137 / 20435 | 2660.3 / 5239.8 / 6743.3 | 5.77 / 5.77 |
| lru | lease_wait | 1 | 14353 / 14776 / 15953 | 58.7 / 74.8 / 94.4 | 5.77 / 5.77 |
| lru | lease_wait | 16 | 10040 / 10224 / 10308 | 1433.7 / 2317.7 / 2793.6 | 5.77 / 5.77 |
| lru | lease_wait | 64 | 9859 / 9925 / 10123 | 5918.9 / 9612.7 / 11447.4 | 5.77 / 5.77 |
| gdsf | read95 | 1 | 18874 / 20973 / 22899 | 38.5 / 50.9 / 60.1 | 4.59 / 4.59 |
| gdsf | read95 | 16 | 17472 / 19408 / 22444 | 689.9 / 1381.6 / 1871.6 | 4.96 / 4.97 |
| gdsf | read95 | 64 | 18429 / 18903 / 19969 | 2824.4 / 5871.6 / 7543.0 | 5.33 / 5.56 |
| gdsf | balanced | 1 | 20429 / 20441 / 20950 | 40.9 / 51.1 / 76.4 | 5.56 / 5.56 |
| gdsf | balanced | 16 | 19615 / 20175 / 23596 | 687.9 / 1313.7 / 1629.1 | 5.59 / 5.59 |
| gdsf | balanced | 64 | 18532 / 19909 / 20301 | 2697.0 / 5512.9 / 7337.9 | 5.69 / 5.72 |
| gdsf | write90 | 1 | 21178 / 24329 / 36722 | 22.0 / 46.4 / 78.8 | 5.72 / 5.72 |
| gdsf | write90 | 16 | 20840 / 21299 / 22228 | 655.5 / 1277.3 / 1489.5 | 5.72 / 5.72 |
| gdsf | write90 | 64 | 21051 / 21280 / 22335 | 2478.6 / 4976.5 / 6273.3 | 5.80 / 5.83 |
| gdsf | lease_wait | 1 | 13283 / 14184 / 14936 | 57.0 / 101.6 / 124.3 | 5.83 / 5.83 |
| gdsf | lease_wait | 16 | 9800 / 10329 / 10627 | 1416.4 / 2255.8 / 2874.1 | 5.83 / 5.83 |
| gdsf | lease_wait | 64 | 9658 / 9931 / 10272 | 5902.8 / 9599.7 / 11304.3 | 5.88 / 5.89 |
| adaptive | read95 | 1 | 15959 / 16911 / 17235 | 49.0 / 64.2 / 73.6 | 4.60 / 4.61 |
| adaptive | read95 | 16 | 19310 / 19968 / 19982 | 695.7 / 1422.2 / 1901.6 | 5.28 / 5.38 |
| adaptive | read95 | 64 | 12881 / 14239 / 16680 | 3770.2 / 7493.2 / 9263.2 | 5.82 / 5.89 |
| adaptive | balanced | 1 | 18056 / 18602 / 18782 | 45.4 / 59.6 / 80.2 | 5.89 / 5.89 |
| adaptive | balanced | 16 | 18285 / 18291 / 19703 | 740.2 / 1403.9 / 1764.4 | 5.89 / 5.89 |
| adaptive | balanced | 64 | 18860 / 19224 / 19533 | 2734.4 / 5664.0 / 7041.6 | 5.95 / 6.00 |
| adaptive | write90 | 1 | 18881 / 19118 / 19479 | 44.0 / 53.3 / 62.2 | 6.00 / 6.00 |
| adaptive | write90 | 16 | 16979 / 17304 / 19962 | 760.6 / 1724.8 / 2114.0 | 6.00 / 6.00 |
| adaptive | write90 | 64 | 14605 / 16375 / 18360 | 3027.0 / 7220.3 / 9587.6 | 6.08 / 6.09 |
| adaptive | lease_wait | 1 | 13204 / 16937 / 25188 | 25.8 / 80.8 / 103.4 | 6.09 / 6.09 |
| adaptive | lease_wait | 16 | 8967 / 9959 / 10544 | 1491.4 / 2436.9 / 3151.9 | 6.09 / 6.09 |
| adaptive | lease_wait | 64 | 8420 / 8441 / 9023 | 6861.1 / 11784.9 / 14590.0 | 6.12 / 6.12 |

Observed symptoms for follow-up measurement: at 16 clients, EIA LRU read95 median throughput fell from 13,735 to 9,030 ops/s while p99 rose from 129 to 5,272 µs; at 64 clients, Adaptive write90 had 16,375 ops/s versus LRU 20,137 and GDSF 21,280, with p99 9,588 µs; at 64 clients, Adaptive lease WAIT p99 was 14,590 µs. These measurements do not isolate mutex time from Python scheduling, loopback transport or allocator effects. A later profiling PR should separate them before optimizing.


## GET wait behind observability requests · 2026-12-21

```sh
cargo bench --locked --bench observability
```

One client repeats a request over loopback TCP. A second thread takes the state mutex for a GET, sleeps 100 µs and repeats, and records how long it waited for the mutex. Each row runs for at least one second and at least 10 requests. "Before" is commit 3f0f7d1 with this benchmark added; "after" counts `COST.STATS CLASSES` in one pass and selects `TOPKEYS` under the lock, then sorts `TOPKEYS` and formats both after release. The policy is GDSF. This is one run of each on x86-64 Linux (i5-11400F, 4 virtual CPUs) with Rust 1.99.1. Times are in µs, before → after.

| Entries | Classes | Repeated request | Request p50 | GET wait p99 | GET wait max |
|---:|---:|---|---:|---:|---:|
| 1,000 | 10 | `COST.STATS TOPKEYS` | 163 → 85 | 164 → 47 | 435 → 317 |
| 1,000 | 10 | `COST.STATS TOPKEYS 100000` | 1,008 → 906 | 1,711 → 83 | 5,200 → 154 |
| 1,000 | 10 | `COST.STATS CLASSES` | 147 → 109 | 129 → 78 | 344 → 201 |
| 100,000 | 10 | `COST.STATS TOPKEYS` | 33,607 → 5,018 | 39,184 → 8,324 | 44,368 → 9,802 |
| 100,000 | 10 | `COST.STATS TOPKEYS 100000` | 165,711 → 130,501 | 173,675 → 0 | 200,396 → 19,690 |
| 100,000 | 10 | `COST.STATS CLASSES` | 27,494 → 15,449 | 40,961 → 27,314 | 45,732 → 28,605 |
| 100,000 | 1,000 | `COST.STATS TOPKEYS` | 24,265 → 2,284 | 46,757 → 3,140 | 54,441 → 3,315 |
| 100,000 | 1,000 | `COST.STATS TOPKEYS 100000` | 152,089 → 131,736 | 164,393 → 0 | 211,703 → 13,543 |
| 100,000 | 1,000 | `COST.STATS CLASSES` | 2,513,862 → 13,367 | 2,773,642 → 17,957 | 2,936,654 → 23,259 |

`CLASSES` scanned every entry once per class. It now makes one pass, so its cost no longer grows with entries times classes. `TOPKEYS` sorted every entry; it now selects the requested number first. With 100,000 entries and a limit that covers them all, the request still takes over 100 ms, but most of that is now outside the lock. Its p99 of 0 does not mean that no GET waits: a blocked GET counts as one sample however long it waits, so read the maximum, 14 to 20 ms.

The benchmark also prints `/metrics`, INFO, plain `COST.STATS` and a GET baseline, which this change does not touch. The GET wait p99 for the first three was 4 to 36 µs with 1,000 entries and 0.9 to 2.1 ms with 100,000. Their formatting does not depend on the number of entries, but the expiration sweep they run first does, so with many entries formatting them outside the lock would save little. The adaptive policy also sums its candidate metadata for these three under the lock; that was not measured. `CLASSES` and `TOPKEYS` still visit every entry under the lock, so their wait grows with the number of entries.

## Independent fill replay · 2026-12-19

These measurements use the corrected simulator on x86-64 Linux with Rust 1.98.1. The timing runs included the companion fixes for #11. The replay tests compare costs directly and can run independently. Replay the fixed-seed inputs from the repository root.

```sh
cargo bench --locked --bench workloads
cargo bench --locked --bench workloads -- --large
cargo bench --locked --bench workloads -- --realistic
cargo test --locked --test bench_replay --test policy_replay
```

Each policy fills its own misses. Savings are the standalone LRU cost minus production cost. A negative value means production cost more than LRU. Across all three modes, the full-state rows matched standalone LRU for shadow hits, misses and cost, including all three phase deltas.

| Trace | Production | Shadow hits / misses | Production µUSD | Shadow and standalone LRU µUSD | Savings µUSD |
|---|---|---:|---:|---:|---:|
| expensive_llm | GDSF-f1+Shadow | 4,969 / 15,031 | 1,148,750 | 95,606,600 | 94,457,850 |
| shifting_hot_set | GDSF-f1+Shadow | 16,761 / 3,239 | 365,200 | 323,900 | -41,300 |
| llm_mixed_100k | Adaptive | 73,683 / 26,317 | 79,929,400 | 192,145,150 | 112,215,750 |
| shifting_uniform_100k | Adaptive | 78,777 / 21,223 | 2,166,300 | 2,122,300 | -44,000 |
| phase_change_150k | Adaptive | 115,350 / 34,650 | 50,209,350 | 103,810,250 | 53,600,900 |
| phase_shift_first | Adaptive | 39,358 / 10,642 | 1,069,700 | 1,064,200 | -5,500 |
| phase_llm_middle | Adaptive | 36,624 / 13,376 | 47,917,850 | 101,682,850 | 53,765,000 |
| phase_shift_final | Adaptive | 39,368 / 10,632 | 1,221,800 | 1,063,200 | -158,600 |
| size_cost_100k | Adaptive | 9,979 / 90,021 | 405,659,533 | 448,965,129 | 43,305,596 |

On the 20,000-read shifting trace, the old simulator priced some misses repeatedly and reported +795,200 µUSD. Filling simulated misses yields −41,300 µUSD, the same result as subtracting direct GDSF-f1 cost from direct LRU cost. Both 20,000-read runs ended with 1,119 logical bytes of Shadow metadata.

### Larger-capacity runs with corrected candidates

Each variant receives the same synthetic trace with 1,000 entries and a 4 MiB logical limit. The shifting generator selects the hot region with probability 85%. Its fallback can also hit that region. The 150k trace runs three uninterrupted 50k phases. Phase rows show deltas for counts and costs, with policy and metadata at the phase end.

Five consecutive release runs produced identical counts, costs and switch decisions. Time columns use the median and range of the five elapsed times, excluding trace generation. Direct-cache timings omit the simulation and accounting work included in Adaptive. All costs are estimates. No external computation or network time was measured.

| Workload | Policy | Hits / misses | Cost µUSD | Evictions | Logical bytes | Shadow / adaptive bytes | Switches | End policy | Median ms [min, max] |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| llm_mixed_100k | LRU | 73,683 / 26,317 | 192,145,150 | 25,317 | 199,411 | 0 / 0 | 0 | LRU | 58.41 [56.80, 59.34] |
| llm_mixed_100k | LFU | 77,817 / 22,183 | 88,841,650 | 21,183 | 199,200 | 0 / 0 | 0 | LFU | 48.43 [46.02, 48.82] |
| llm_mixed_100k | GDSF-f1 | 72,203 / 27,797 | 78,183,300 | 26,797 | 200,093 | 0 / 0 | 0 | GDSF-f1 | 58.73 [55.49, 59.46] |
| llm_mixed_100k | GDSF-f0 | 77,825 / 22,175 | 88,841,250 | 21,175 | 199,196 | 0 / 0 | 0 | GDSF-f0 | 49.75 [47.55, 72.71] |
| llm_mixed_100k | Adaptive | 72,246 / 27,754 | 79,929,400 | 26,754 | 200,091 | 71,411 / 286,704 | 1 | GDSF-f1 | 207.44 [202.36, 218.08] |
| shifting_uniform_100k | LRU | 78,777 / 21,223 | 2,122,300 | 20,223 | 201,901 | 0 / 0 | 0 | LRU | 51.48 [50.37, 53.87] |
| shifting_uniform_100k | LFU | 19,112 / 80,888 | 8,088,800 | 79,888 | 200,958 | 0 / 0 | 0 | LFU | 93.53 [89.81, 100.91] |
| shifting_uniform_100k | GDSF-f1 | 70,782 / 29,218 | 2,921,800 | 28,218 | 201,961 | 0 / 0 | 0 | GDSF-f1 | 64.89 [60.37, 77.65] |
| shifting_uniform_100k | GDSF-f0 | 20,067 / 79,933 | 7,993,300 | 78,933 | 201,121 | 0 / 0 | 0 | GDSF-f0 | 95.90 [88.24, 99.70] |
| shifting_uniform_100k | Adaptive | 78,337 / 21,663 | 2,166,300 | 20,663 | 201,901 | 73,901 / 292,820 | 6 | LRU | 206.53 [199.29, 209.74] |
| phase_change_150k | LRU | 115,350 / 34,650 | 103,810,250 | 33,650 | 201,882 | 0 / 0 | 0 | LRU | 80.01 [78.24, 84.98] |
| phase_change_150k | LFU | 30,835 / 119,165 | 1,160,168,550 | 118,165 | 200,933 | 0 / 0 | 0 | LFU | 140.41 [135.42, 143.87] |
| phase_change_150k | GDSF-f1 | 85,078 / 64,922 | 51,715,450 | 63,922 | 200,465 | 0 / 0 | 0 | GDSF-f1 | 111.75 [108.10, 119.70] |
| phase_change_150k | GDSF-f0 | 42,176 / 107,824 | 599,459,350 | 106,824 | 200,926 | 0 / 0 | 0 | GDSF-f0 | 131.65 [126.14, 136.64] |
| phase_change_150k | Adaptive | 114,085 / 35,915 | 50,209,350 | 34,915 | 201,882 | 73,882 / 291,280 | 6 | LRU | 306.79 [299.20, 331.63] |
| size_cost_100k | LRU | 9,979 / 90,021 | 448,965,129 | 89,021 | 1,046,366 | 0 / 0 | 0 | LRU | 126.89 [122.95, 131.46] |
| size_cost_100k | LFU | 9,955 / 90,045 | 449,065,143 | 89,045 | 1,129,025 | 0 / 0 | 0 | LFU | 116.15 [111.64, 117.28] |
| size_cost_100k | GDSF-f1 | 9,901 / 90,099 | 404,669,637 | 89,099 | 179,581 | 0 / 0 | 0 | GDSF-f1 | 125.46 [121.59, 128.81] |
| size_cost_100k | GDSF-f0 | 9,957 / 90,043 | 448,875,160 | 89,043 | 1,116,929 | 0 / 0 | 0 | GDSF-f0 | 114.73 [112.57, 118.21] |
| size_cost_100k | Adaptive | 9,906 / 90,094 | 405,659,533 | 89,094 | 171,519 | 72,894 / 290,780 | 1 | GDSF-f1 | 325.74 [309.41, 348.97] |
| phase_shift_first | LRU | 39,358 / 10,642 | 1,064,200 | 9,642 | 201,868 | 0 / 0 | 0 | LRU | 25.39 [24.50, 26.52] |
| phase_shift_first | LFU | 9,046 / 40,954 | 4,095,400 | 39,954 | 200,958 | 0 / 0 | 0 | LFU | 47.05 [45.61, 49.35] |
| phase_shift_first | GDSF-f1 | 35,549 / 14,451 | 1,445,100 | 13,451 | 201,949 | 0 / 0 | 0 | GDSF-f1 | 30.94 [29.89, 41.09] |
| phase_shift_first | GDSF-f0 | 10,045 / 39,955 | 3,995,500 | 38,955 | 201,127 | 0 / 0 | 0 | GDSF-f0 | 46.97 [45.29, 52.81] |
| phase_shift_first | Adaptive | 39,303 / 10,697 | 1,069,700 | 9,697 | 201,868 | 73,868 / 292,775 | 2 | LRU | 98.42 [97.75, 100.94] |
| phase_llm_middle | LRU | 36,624 / 13,376 | 101,682,850 | 13,376 | 199,382 | 0 / 0 | 0 | LRU | 29.55 [28.50, 31.15] |
| phase_llm_middle | LFU | 11,764 / 38,236 | 1,152,075,650 | 38,236 | 200,931 | 0 / 0 | 0 | LFU | 46.22 [44.34, 46.84] |
| phase_llm_middle | GDSF-f1 | 36,081 / 13,919 | 46,615,150 | 13,919 | 200,008 | 0 / 0 | 0 | GDSF-f1 | 28.79 [27.85, 29.78] |
| phase_llm_middle | GDSF-f0 | 23,048 / 26,952 | 591,372,150 | 26,952 | 200,843 | 0 / 0 | 0 | GDSF-f0 | 35.53 [34.09, 36.12] |
| phase_llm_middle | Adaptive | 37,000 / 13,000 | 47,917,850 | 13,000 | 199,978 | 71,382 / 288,321 | 1 | GDSF-f1 | 103.53 [99.92, 124.19] |
| phase_shift_final | LRU | 39,368 / 10,632 | 1,063,200 | 10,632 | 201,882 | 0 / 0 | 0 | LRU | 25.40 [25.18, 27.31] |
| phase_shift_final | LFU | 10,025 / 39,975 | 3,997,500 | 39,975 | 200,933 | 0 / 0 | 0 | LFU | 47.14 [45.47, 48.11] |
| phase_shift_final | GDSF-f1 | 13,448 / 36,552 | 3,655,200 | 36,552 | 200,465 | 0 / 0 | 0 | GDSF-f1 | 51.40 [49.90, 52.66] |
| phase_shift_final | GDSF-f0 | 9,083 / 40,917 | 4,091,700 | 40,917 | 200,926 | 0 / 0 | 0 | GDSF-f0 | 48.76 [46.76, 49.43] |
| phase_shift_final | Adaptive | 37,782 / 12,218 | 1,221,800 | 12,218 | 201,882 | 73,882 / 291,280 | 3 | LRU | 103.73 [100.30, 106.49] |

Accurate candidate histories changed the controller's choices. Compared with the earlier run below, the standalone shifting trace went from two switches to six and cost rose from 2,127,800 to 2,166,300 µUSD. The three-phase run went from four switches to six and cost rose from 50,162,650 to 50,209,350 µUSD. Correcting past estimates cannot guarantee the best policy for future requests.

---

## Historical results before independent fills · 2026-12-17

The remaining tables preserve the earlier implementation's measurements, including the original Criterion results. Use the tables above for current adaptive decisions and Shadow estimates.

These are executed measurements from 2026-12-17 (UTC) on Linux 7.2.15+kali-amd64, x86_64, 12th Gen Intel Core i3-1215U (8 logical CPUs), 7.5 GiB RAM, `rustc 1.100.1`. Timings vary with system load.

## Reading the shadow columns

The workload CSV appends `shadow_lru_hits`, `shadow_lru_misses`, `shadow_lru_cost_micro_usd` and `eviction_savings_micro_usd`. Direct-cache variants leave these fields empty. A negative saving means production cost more than the simulated LRU. Each phase reports changes since its previous checkpoint. Compare the shadow columns with the standalone LRU row on the same trace to check the simulation.

## Reproduce

From the repository root:

```sh
cargo bench --bench workloads
cargo bench --bench workloads -- --large
cargo bench --bench eviction -- --noplot
```

`benches/support/mod.rs` generates deterministic traces using a fixed xorshift seed. The original non-stampede run replays 400 operations with `max_entries=16` and `max_bytes=4096`. Uniform draws 64 keys; Zipfian samples integer harmonic rank weights; hot-set puts 80% of accesses in 8 keys; shifting hot-set moves those 8 keys halfway through. LLM and SQL workloads assign high recomputation costs to selected keys. Large cheap values are 512 bytes; small expensive values are 8 bytes. Cold single-access uses 400 unique keys. Stampede runs 20 rounds of 8 simultaneous acquisitions for economic metrics, and one round of 4 for Criterion. Each successful stampede fill costs 1,000 micro-USD.

LRU, GDSF with initial frequency 1, and GDSF with initial frequency 0 use the same direct cache API and limits. `GDSF-f1+Shadow` uses the full `ServerState`, including Shadow LRU and economic accounting. The timing difference therefore includes all extra state work, and is not an isolated Shadow LRU allocation cost. For stampede, baseline variants use the same cache and lease coordinator under one mutex, while the Shadow variant uses the full state. `shadow_metadata_bytes` is the separate estimate outside the simulated cache limit.

The economic run counts estimated recomputation cost only on cache misses or completed fills. It does not measure actual billed expenditure. Its `elapsed_ns`, throughput, and latency are one executed run; the trace and counts are reproducible, while timings vary. In the stampede rows, `ops` counts acquisition attempts and `misses` counts lease grants; WAIT replies are not second misses.

## Original 400-operation deterministic economic run


The original expensive LLM result is a **small, deterministic 400-operation trace**. It is useful for checking policy behavior quickly, but it can be sensitive to initial cache filling and a short sequence of key choices. The separate 20,000-operation run below uses the same generator, costs, and memory budget to show whether the policy pattern persists over a longer trace. It is still one deterministic workload, not a claim about production traffic or statistical confidence.

**Initial frequency audit.** `GDSF-f1` gives a new item its cost-weighted priority immediately. `GDSF-f0` starts it at the inflation value `L`; an expensive item must receive a hit before its high cost raises its priority. That explains why f0 can have a similar or even higher hit rate yet incur much higher estimated cost on the LLM traces. On `cold_single_access`, every key appears once: LRU, f1, and f0 each record 0 hits, 400 misses, and 4,000,000 micro-USD. Their insertion priorities can change which unused key is evicted, but cannot avoid a recomputation in this trace. The small timing differences there are measured runtime variation, not an economic win for either frequency setting.

| Workload | Variant | Ops | Hits | Misses | Hit ratio | Est. cost (micro-USD) | Evictions | Memory B | Shadow metadata B | Stampede avoided (micro-USD) | Elapsed ns | Ops/s | µs/op |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| uniform_random | LRU | 400 | 93 | 307 | 0.2325 | 30700 | 291 | 1630 | 0 | 0 | 195188 | 2049306.3 | 0.488 |
| uniform_random | GDSF-f1 | 400 | 89 | 311 | 0.2225 | 31100 | 295 | 1630 | 0 | 0 | 177978 | 2247468.8 | 0.445 |
| uniform_random | GDSF-f0 | 400 | 97 | 303 | 0.2425 | 30300 | 287 | 1632 | 0 | 0 | 166034 | 2409145.1 | 0.415 |
| uniform_random | GDSF-f1+Shadow | 400 | 89 | 311 | 0.2225 | 31100 | 295 | 1630 | 1118 | 0 | 343487 | 1164527.3 | 0.859 |
| zipfian | LRU | 400 | 220 | 180 | 0.5500 | 18000 | 164 | 1626 | 0 | 0 | 135494 | 2952160.2 | 0.339 |
| zipfian | GDSF-f1 | 400 | 242 | 158 | 0.6050 | 15800 | 142 | 1623 | 0 | 0 | 137205 | 2915345.7 | 0.343 |
| zipfian | GDSF-f0 | 400 | 245 | 155 | 0.6125 | 15500 | 139 | 1623 | 0 | 0 | 132398 | 3021193.7 | 0.331 |
| zipfian | GDSF-f1+Shadow | 400 | 242 | 158 | 0.6050 | 15800 | 142 | 1623 | 1116 | 0 | 275852 | 1450052.9 | 0.690 |
| hot_set | LRU | 400 | 321 | 79 | 0.8025 | 7900 | 63 | 1624 | 0 | 0 | 112248 | 3563537.9 | 0.281 |
| hot_set | GDSF-f1 | 400 | 324 | 76 | 0.8100 | 7600 | 60 | 1624 | 0 | 0 | 115248 | 3470776.1 | 0.288 |
| hot_set | GDSF-f0 | 400 | 323 | 77 | 0.8075 | 7700 | 61 | 1624 | 0 | 0 | 123239 | 3245725.8 | 0.308 |
| hot_set | GDSF-f1+Shadow | 400 | 324 | 76 | 0.8100 | 7600 | 60 | 1624 | 1114 | 0 | 245712 | 1627922.1 | 0.614 |
| shifting_hot_set | LRU | 400 | 323 | 77 | 0.8075 | 7700 | 61 | 1630 | 0 | 0 | 109772 | 3643916.5 | 0.274 |
| shifting_hot_set | GDSF-f1 | 400 | 310 | 90 | 0.7750 | 9000 | 74 | 1627 | 0 | 0 | 169283 | 2362907.1 | 0.423 |
| shifting_hot_set | GDSF-f0 | 400 | 306 | 94 | 0.7650 | 9400 | 78 | 1624 | 0 | 0 | 83864 | 4769627.0 | 0.210 |
| shifting_hot_set | GDSF-f1+Shadow | 400 | 310 | 90 | 0.7750 | 9000 | 74 | 1627 | 1118 | 0 | 159334 | 2510449.7 | 0.398 |
| expensive_llm | LRU | 400 | 93 | 307 | 0.2325 | 1813550 | 291 | 1630 | 0 | 0 | 107473 | 3721865.0 | 0.269 |
| expensive_llm | GDSF-f1 | 400 | 88 | 312 | 0.2200 | 415200 | 296 | 1624 | 0 | 0 | 112447 | 3557231.4 | 0.281 |
| expensive_llm | GDSF-f0 | 400 | 97 | 303 | 0.2425 | 2163000 | 287 | 1632 | 0 | 0 | 103262 | 3873641.8 | 0.258 |
| expensive_llm | GDSF-f1+Shadow | 400 | 88 | 312 | 0.2200 | 415200 | 296 | 1624 | 1119 | 0 | 221318 | 1807354.1 | 0.553 |
| expensive_sql | LRU | 400 | 93 | 307 | 0.2325 | 293420 | 291 | 1630 | 0 | 0 | 105425 | 3794166.5 | 0.264 |
| expensive_sql | GDSF-f1 | 400 | 90 | 310 | 0.2250 | 70040 | 294 | 1629 | 0 | 0 | 110159 | 3631115.0 | 0.275 |
| expensive_sql | GDSF-f0 | 400 | 97 | 303 | 0.2425 | 325260 | 287 | 1632 | 0 | 0 | 104269 | 3836231.3 | 0.261 |
| expensive_sql | GDSF-f1+Shadow | 400 | 90 | 310 | 0.2250 | 70040 | 294 | 1629 | 1118 | 0 | 220987 | 1810061.2 | 0.552 |
| large_cheap | LRU | 400 | 37 | 363 | 0.0925 | 363 | 356 | 4074 | 0 | 0 | 105482 | 3792116.2 | 0.264 |
| large_cheap | GDSF-f1 | 400 | 36 | 364 | 0.0900 | 364 | 357 | 4074 | 0 | 0 | 102896 | 3887420.3 | 0.257 |
| large_cheap | GDSF-f0 | 400 | 33 | 367 | 0.0825 | 367 | 360 | 4073 | 0 | 0 | 102772 | 3892110.7 | 0.257 |
| large_cheap | GDSF-f1+Shadow | 400 | 36 | 364 | 0.0900 | 364 | 357 | 4074 | 490 | 0 | 213155 | 1876568.7 | 0.533 |
| small_expensive | LRU | 400 | 93 | 307 | 0.2325 | 614000 | 291 | 1246 | 0 | 0 | 154496 | 2589063.8 | 0.386 |
| small_expensive | GDSF-f1 | 400 | 89 | 311 | 0.2225 | 622000 | 295 | 1246 | 0 | 0 | 169756 | 2356323.2 | 0.424 |
| small_expensive | GDSF-f0 | 400 | 97 | 303 | 0.2425 | 606000 | 287 | 1248 | 0 | 0 | 303468 | 1318096.1 | 0.759 |
| small_expensive | GDSF-f1+Shadow | 400 | 89 | 311 | 0.2225 | 622000 | 295 | 1246 | 1118 | 0 | 401738 | 995673.8 | 1.004 |
| cold_single_access | LRU | 400 | 0 | 400 | 0.0000 | 4000000 | 384 | 1392 | 0 | 0 | 128878 | 3103710.5 | 0.322 |
| cold_single_access | GDSF-f1 | 400 | 0 | 400 | 0.0000 | 4000000 | 384 | 1392 | 0 | 0 | 129225 | 3095376.3 | 0.323 |
| cold_single_access | GDSF-f0 | 400 | 0 | 400 | 0.0000 | 4000000 | 384 | 1392 | 0 | 0 | 127319 | 3141714.9 | 0.318 |
| cold_single_access | GDSF-f1+Shadow | 400 | 0 | 400 | 0.0000 | 4000000 | 384 | 1392 | 1136 | 0 | 270793 | 1477143.1 | 0.677 |
| concurrent_stampede | LRU | 160 | 0 | 20 | 0.0000 | 20000 | 4 | 1322 | 0 | 140000 | 6593150 | 24267.6 | 41.207 |
| concurrent_stampede | GDSF-f1 | 160 | 0 | 20 | 0.0000 | 20000 | 4 | 1318 | 0 | 140000 | 2785582 | 57438.6 | 17.410 |
| concurrent_stampede | GDSF-f0 | 160 | 0 | 20 | 0.0000 | 20000 | 4 | 1322 | 0 | 140000 | 3231642 | 49510.4 | 20.198 |
| concurrent_stampede | GDSF-f1+Shadow | 160 | 0 | 20 | 0.0000 | 20000 | 4 | 1318 | 1194 | 140000 | 2785676 | 57436.7 | 17.410 |

## Larger 20,000-operation deterministic run

The same `max_entries=16`, `max_bytes=4096`, fixed xorshift seed, and per-key costs apply to every variant. `elapsed_ns`, ops/s, and µs/op are from this one executed run and will vary on rerun.

| Workload | Variant | Ops | Hits | Misses | Hit ratio | Est. cost (micro-USD) | Evictions | Memory B | Shadow metadata B | Stampede avoided (micro-USD) | Elapsed ns | Ops/s | µs/op |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| expensive_llm | LRU | 20000 | 4969 | 15031 | 0.2485 | 95606600 | 15015 | 1631 | 0 | 0 | 9943298 | 2011405.1 | 0.497 |
| expensive_llm | GDSF-f1 | 20000 | 5017 | 14983 | 0.2509 | 1148750 | 14967 | 1624 | 0 | 0 | 8236977 | 2428075.3 | 0.412 |
| expensive_llm | GDSF-f0 | 20000 | 5011 | 14989 | 0.2505 | 26523650 | 14973 | 1624 | 0 | 0 | 5611402 | 3564171.7 | 0.281 |
| expensive_llm | GDSF-f1+Shadow | 20000 | 5017 | 14983 | 0.2509 | 1148750 | 14967 | 1624 | 1120 | 0 | 10947359 | 1826924.6 | 0.547 |
| shifting_hot_set | LRU | 20000 | 16761 | 3239 | 0.8380 | 323900 | 3223 | 1631 | 0 | 0 | 3473029 | 5758662.0 | 0.174 |
| shifting_hot_set | GDSF-f1 | 20000 | 16348 | 3652 | 0.8174 | 365200 | 3636 | 1624 | 0 | 0 | 3597866 | 5558850.7 | 0.180 |
| shifting_hot_set | GDSF-f0 | 20000 | 16026 | 3974 | 0.8013 | 397400 | 3958 | 1624 | 0 | 0 | 3427485 | 5835182.4 | 0.171 |
| shifting_hot_set | GDSF-f1+Shadow | 20000 | 16348 | 3652 | 0.8174 | 365200 | 3636 | 1624 | 1120 | 0 | 7198904 | 2778200.7 | 0.360 |

For the larger LLM trace, GDSF-f1 recorded 5,017 hits and 1,148,750 micro-USD estimated cost, while f0 recorded 5,011 hits and 26,523,650 micro-USD. LRU recorded 4,969 hits and 95,606,600 micro-USD. The longer trace supports the earlier observation that cost-weighted first admission matters for these expensive keys. On the shifting hot-set, LRU recorded 16,761 hits and 323,900 micro-USD; GDSF-f1 recorded 16,348 hits and 365,200 micro-USD; f0 recorded 16,026 hits and 397,400 micro-USD. Frequency and aging can retain formerly hot entries after the hot set moves.

The full GDSF-f1+Shadow state reported 1,120 estimated shadow metadata bytes at the end of both larger runs. Its LLM run took 10,947,359 ns versus 8,236,977 ns for direct GDSF-f1; its shifting hot-set run took 7,198,904 ns versus 3,597,866 ns. This in-process trade-off pays extra CPU time to keep counterfactual LRU and accounting data. It includes `ServerState` dispatch and attribution work as well as Shadow LRU, so these timings do not isolate the simulator's own CPU cost. The Shadow view is observational and does not change Production's hit, miss, or eviction choices.

## Criterion throughput and latency

Criterion 0.5.1 used 10 samples, 50 ms warm-up, and 120 ms measurement time per case. Values below are the middle estimates printed by the executed run. Each non-stampede iteration processes 400 operations; stampede iterations process 4 concurrent acquisition attempts. Throughput units are Criterion's elements per second.

| Workload | Variant | Time per iteration | Throughput |
|---|---|---:|---:|
| uniform_random | LRU | 96.430 µs | 4.1481 Melem/s |
| uniform_random | GDSF-f1 | 96.207 µs | 4.1577 Melem/s |
| uniform_random | GDSF-f0 | 91.094 µs | 4.3910 Melem/s |
| uniform_random | GDSF-f1+Shadow | 218.69 µs | 1.8291 Melem/s |
| zipfian | LRU | 78.394 µs | 5.1024 Melem/s |
| zipfian | GDSF-f1 | 78.540 µs | 5.0929 Melem/s |
| zipfian | GDSF-f0 | 75.514 µs | 5.2970 Melem/s |
| zipfian | GDSF-f1+Shadow | 163.77 µs | 2.4425 Melem/s |
| hot_set | LRU | 66.270 µs | 6.0359 Melem/s |
| hot_set | GDSF-f1 | 66.407 µs | 6.0235 Melem/s |
| hot_set | GDSF-f0 | 65.545 µs | 6.1027 Melem/s |
| hot_set | GDSF-f1+Shadow | 141.18 µs | 2.8332 Melem/s |
| shifting_hot_set | LRU | 67.299 µs | 5.9437 Melem/s |
| shifting_hot_set | GDSF-f1 | 68.874 µs | 5.8077 Melem/s |
| shifting_hot_set | GDSF-f0 | 69.672 µs | 5.7412 Melem/s |
| shifting_hot_set | GDSF-f1+Shadow | 143.29 µs | 2.7916 Melem/s |
| expensive_llm | LRU | 94.438 µs | 4.2356 Melem/s |
| expensive_llm | GDSF-f1 | 101.22 µs | 3.9517 Melem/s |
| expensive_llm | GDSF-f0 | 90.372 µs | 4.4262 Melem/s |
| expensive_llm | GDSF-f1+Shadow | 214.86 µs | 1.8617 Melem/s |
| expensive_sql | LRU | 93.940 µs | 4.2580 Melem/s |
| expensive_sql | GDSF-f1 | 98.688 µs | 4.0532 Melem/s |
| expensive_sql | GDSF-f0 | 97.230 µs | 4.1139 Melem/s |
| expensive_sql | GDSF-f1+Shadow | 213.30 µs | 1.8753 Melem/s |
| large_cheap | LRU | 89.581 µs | 4.4652 Melem/s |
| large_cheap | GDSF-f1 | 88.380 µs | 4.5259 Melem/s |
| large_cheap | GDSF-f0 | 93.617 µs | 4.2727 Melem/s |
| large_cheap | GDSF-f1+Shadow | 209.24 µs | 1.9117 Melem/s |
| small_expensive | LRU | 93.274 µs | 4.2885 Melem/s |
| small_expensive | GDSF-f1 | 104.24 µs | 3.8374 Melem/s |
| small_expensive | GDSF-f0 | 94.998 µs | 4.2106 Melem/s |
| small_expensive | GDSF-f1+Shadow | 216.58 µs | 1.8469 Melem/s |
| cold_single_access | LRU | 100.64 µs | 3.9745 Melem/s |
| cold_single_access | GDSF-f1 | 105.45 µs | 3.7932 Melem/s |
| cold_single_access | GDSF-f0 | 103.23 µs | 3.8750 Melem/s |
| cold_single_access | GDSF-f1+Shadow | 238.37 µs | 1.6781 Melem/s |
| concurrent_stampede | LRU | 83.986 µs | 47.627 Kelem/s |
| concurrent_stampede | GDSF-f1 | 80.971 µs | 49.400 Kelem/s |
| concurrent_stampede | GDSF-f0 | 79.334 µs | 50.420 Kelem/s |
| concurrent_stampede | GDSF-f1+Shadow | 80.533 µs | 49.669 Kelem/s |

The expensive LLM trace illustrates why monetary cost can improve while hit ratio falls: LRU recorded 93 hits and 1,813,550 micro-USD of estimated recomputation; GDSF-f1 recorded 88 hits and 415,200 micro-USD. The shifting hot-set trace favors LRU in this run (77 misses versus GDSF-f1's 90). These are workload-specific outcomes, not general performance guarantees.

## Realistic-capacity deterministic run (executed 2026-12-17)

Run `cargo bench --bench workloads -- --realistic` to replay the fixed xorshift traces. Every policy receives the same operations and a **1,000-entry, 4 MiB logical capacity**. The LLM case uses 100,000 Zipfian requests over 5,000 ordinary keys plus a unique cold expensive call every 97th operation. The uniform case uses 100,000 requests over 5,000 keys, with 85% of requests in a 500-key hot region that shifts every 5,000 operations. The size/cost case uses 100,000 requests over 10,000 keys: half have 2,048-byte cheap values and half 32-byte expensive values. The phase case has 50,000 shifting requests, 50,000 LLM requests, and 50,000 shifting requests. LLM and shifting keys have distinct prefixes so a key's assigned economic cost does not change across phases.

LRU, LFU, GDSF-f1, and GDSF-f0 use the direct cache. Adaptive uses the full `ServerState`, including the existing Shadow LRU, three additional metadata-only competitors, and attribution accounting. `Shadow LRU B` and `Adaptive B` are separate estimated metadata sizes at the end of a run, outside the logical production budget. Adaptive starts with LRU, evaluates every 2,000 reads, observes a 1,000-read switch cooldown, and requires at least a 3% windowed cost gain. Timings below are **one run** in milliseconds; they are not isolated controller overhead measurements.

| Workload | Policy | Hits/misses | Hit rate | Est. cost µUSD | Evictions | Logical bytes | Shadow LRU B | Adaptive B | Switches | End policy | Elapsed ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|
| llm_mixed_100k | LRU | 73683/26317 | 73.68% | 192,145,150 | 25,317 | 199,411 | 0 | 0 | 0 | LRU | 68.50 |
| llm_mixed_100k | LFU | 77817/22183 | 77.82% | 88,841,650 | 21,183 | 199,200 | 0 | 0 | 0 | LFU | 57.48 |
| llm_mixed_100k | GDSF-f1 | 72203/27797 | 72.20% | 78,183,300 | 26,797 | 200,093 | 0 | 0 | 0 | GDSF-f1 | 63.21 |
| llm_mixed_100k | GDSF-f0 | 77825/22175 | 77.83% | 88,841,250 | 21,175 | 199,196 | 0 | 0 | 0 | GDSF-f0 | 59.44 |
| llm_mixed_100k | Adaptive | 72246/27754 | 72.25% | 79,929,400 | 26,754 | 200,091 | 71,580 | 287,051 | 1 | GDSF-f1 | 253.98 |
| shifting_uniform_100k | LRU | 78777/21223 | 78.78% | 2,122,300 | 20,223 | 201,901 | 0 | 0 | 0 | LRU | 51.69 |
| shifting_uniform_100k | LFU | 19112/80888 | 19.11% | 8,088,800 | 79,888 | 200,958 | 0 | 0 | 0 | LFU | 124.47 |
| shifting_uniform_100k | GDSF-f1 | 70782/29218 | 70.78% | 2,921,800 | 28,218 | 201,961 | 0 | 0 | 0 | GDSF-f1 | 65.85 |
| shifting_uniform_100k | GDSF-f0 | 20067/79933 | 20.07% | 7,993,300 | 78,933 | 201,121 | 0 | 0 | 0 | GDSF-f0 | 98.55 |
| shifting_uniform_100k | Adaptive | 78722/21278 | 78.72% | 2,127,800 | 20,278 | 201,901 | 73,901 | 293,679 | 2 | LRU | 277.77 |
| phase_change_150k | LRU | 115350/34650 | 76.90% | 103,810,250 | 33,650 | 201,882 | 0 | 0 | 0 | LRU | 98.91 |
| phase_change_150k | LFU | 30835/119165 | 20.56% | 1,160,168,550 | 118,165 | 200,933 | 0 | 0 | 0 | LFU | 184.89 |
| phase_change_150k | GDSF-f1 | 85078/64922 | 56.72% | 51,715,450 | 63,922 | 200,465 | 0 | 0 | 0 | GDSF-f1 | 142.28 |
| phase_change_150k | GDSF-f0 | 42176/107824 | 28.12% | 599,459,350 | 106,824 | 200,926 | 0 | 0 | 0 | GDSF-f0 | 161.81 |
| phase_change_150k | Adaptive | 114552/35448 | 76.37% | 50,162,650 | 34,448 | 201,882 | 73,882 | 291,827 | 4 | LRU | 882.62 |
| size_cost_100k | LRU | 9979/90021 | 9.98% | 448,965,129 | 89,021 | 1,046,366 | 0 | 0 | 0 | LRU | 332.88 |
| size_cost_100k | LFU | 9955/90045 | 9.96% | 449,065,143 | 89,045 | 1,129,025 | 0 | 0 | 0 | LFU | 245.31 |
| size_cost_100k | GDSF-f1 | 9901/90099 | 9.90% | 404,669,637 | 89,099 | 179,581 | 0 | 0 | 0 | GDSF-f1 | 297.28 |
| size_cost_100k | GDSF-f0 | 9957/90043 | 9.96% | 448,875,160 | 89,043 | 1,116,929 | 0 | 0 | 0 | GDSF-f0 | 210.38 |
| size_cost_100k | Adaptive | 9906/90094 | 9.91% | 405,659,533 | 89,094 | 171,519 | 72,879 | 290,803 | 1 | GDSF-f1 | 1326.33 |

### Phase-change detail (50,000 operations per phase)

Each phase row is a delta from the same uninterrupted 150,000-operation run; memory and policy are the end-of-phase snapshot. `Switches` counts switches in that phase.

| Workload | Policy | Hits/misses | Hit rate | Est. cost µUSD | Evictions | Logical bytes | Shadow LRU B | Adaptive B | Switches | End policy | Elapsed ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|
| phase_shift_first | LRU | 39358/10642 | 78.72% | 1,064,200 | 9,642 | 201,868 | 0 | 0 | 0 | LRU | 33.49 |
| phase_llm_middle | LRU | 36624/13376 | 73.25% | 101,682,850 | 13,376 | 199,382 | 0 | 0 | 0 | LRU | 36.25 |
| phase_shift_final | LRU | 39368/10632 | 78.74% | 1,063,200 | 10,632 | 201,882 | 0 | 0 | 0 | LRU | 29.18 |
| phase_shift_first | LFU | 9046/40954 | 18.09% | 4,095,400 | 39,954 | 200,958 | 0 | 0 | 0 | LFU | 63.49 |
| phase_llm_middle | LFU | 11764/38236 | 23.53% | 1,152,075,650 | 38,236 | 200,931 | 0 | 0 | 0 | LFU | 59.43 |
| phase_shift_final | LFU | 10025/39975 | 20.05% | 3,997,500 | 39,975 | 200,933 | 0 | 0 | 0 | LFU | 61.96 |
| phase_shift_first | GDSF-f1 | 35549/14451 | 71.10% | 1,445,100 | 13,451 | 201,949 | 0 | 0 | 0 | GDSF-f1 | 48.75 |
| phase_llm_middle | GDSF-f1 | 36081/13919 | 72.16% | 46,615,150 | 13,919 | 200,008 | 0 | 0 | 0 | GDSF-f1 | 37.28 |
| phase_shift_final | GDSF-f1 | 13448/36552 | 26.90% | 3,655,200 | 36,552 | 200,465 | 0 | 0 | 0 | GDSF-f1 | 56.26 |
| phase_shift_first | GDSF-f0 | 10045/39955 | 20.09% | 3,995,500 | 38,955 | 201,127 | 0 | 0 | 0 | GDSF-f0 | 51.52 |
| phase_llm_middle | GDSF-f0 | 23048/26952 | 46.10% | 591,372,150 | 26,952 | 200,843 | 0 | 0 | 0 | GDSF-f0 | 38.64 |
| phase_shift_final | GDSF-f0 | 9083/40917 | 18.17% | 4,091,700 | 40,917 | 200,926 | 0 | 0 | 0 | GDSF-f0 | 71.66 |
| phase_shift_first | Adaptive | 39303/10697 | 78.61% | 1,069,700 | 9,697 | 201,868 | 73,868 | 293,461 | 2 | LRU | 305.32 |
| phase_llm_middle | Adaptive | 37000/13000 | 74.00% | 47,917,850 | 13,000 | 199,978 | 71,546 | 288,937 | 1 | GDSF-f1 | 261.06 |
| phase_shift_final | Adaptive | 38249/11751 | 76.50% | 1,175,100 | 11,751 | 201,882 | 73,882 | 291,827 | 1 | LRU | 316.23 |

The adaptive controller switched to GDSF-f1 in the mixed-cost middle phase and back to LRU in the final shifting phase. Its total phase-change estimated cost (50,162,650 µUSD) was lower than static GDSF-f1 (51,715,450 µUSD) and LRU (103,810,250 µUSD), but it did **not** match an oracle's best policy in every phase. In the final shifting phase it incurred 1,175,100 µUSD versus static LRU's 1,063,200 µUSD (10.5% more). On the standalone LLM run it incurred 79,929,400 µUSD versus static GDSF-f1's 78,183,300 µUSD (2.2% more). On the standalone shifting run it incurred 2,127,800 µUSD versus LRU's 2,122,300 µUSD (0.26% more). The standalone size/cost run likewise favored GDSF-f1 (404,669,637 µUSD) over Adaptive (405,659,533 µUSD).

The adaptive path also costs CPU and metadata. The single-run table above recorded 253.98 ms versus 63.21 ms for direct GDSF-f1 on LLM; 277.77 ms versus 51.69 ms for direct LRU on shifting; and 882.62 ms versus 98.91 ms for direct LRU on phase change. The last figure was high relative to the five-run check below. The timings include Shadow LRU and all `ServerState` accounting, as well as the three candidate indexes and controller. Adaptive held roughly 69.9–72.2 KiB of standard Shadow LRU metadata plus 280.3–286.8 KiB of **separate, additive** candidate metadata in these end snapshots. Combined, those estimates were 8.55–8.76% of a 4 MiB logical budget, outside production's capacity accounting. They are not allocator RSS. No network or external recomputation was measured.

### Five-run release timing check

Executed `cargo bench --bench workloads -- --realistic` five consecutive times and selected the LLM, shifting, and phase-change rows for LRU, GDSF-f1, and Adaptive. Each invocation replays all realistic variants; trace generation occurs before each row's elapsed timer starts. These are **single-trace wall times**, not Criterion estimates. Economics and switch counts were identical across the five runs. Median, minimum, and maximum use the five measured `elapsed_ns` values; µs/op divides each statistic by 100,000 or 150,000 operations. The host and toolchain are listed at the top of this document.

| Trace | Policy | Median ms | Min ms | Max ms | µs/op median [min, max] |
|---|---|---:|---:|---:|---:|
| LLM 100k | LRU | 60.656 | 57.930 | 85.396 | 0.607 [0.579, 0.854] |
| LLM 100k | GDSF-f1 | 64.095 | 57.280 | 66.725 | 0.641 [0.573, 0.667] |
| LLM 100k | Adaptive | 247.284 | 230.934 | 417.386 | 2.473 [2.309, 4.174] |
| Shifting 100k | LRU | 55.221 | 50.604 | 113.758 | 0.552 [0.506, 1.138] |
| Shifting 100k | GDSF-f1 | 63.624 | 63.022 | 98.345 | 0.636 [0.630, 0.983] |
| Shifting 100k | Adaptive | 367.212 | 200.100 | 392.807 | 3.672 [2.001, 3.928] |
| Phase change 150k | LRU | 140.213 | 84.675 | 194.393 | 0.935 [0.565, 1.296] |
| Phase change 150k | GDSF-f1 | 122.369 | 113.894 | 199.766 | 0.816 [0.759, 1.332] |
| Phase change 150k | Adaptive | 323.896 | 309.239 | 642.510 | 2.159 [2.062, 4.283] |

The earlier 882.62 ms phase-change Adaptive run was above all five repeats. In this sample, its **median per-op time was lower** than both 100k Adaptive medians. The three 50k phases within the five repeats had Adaptive median times of 112.604, 111.367, and 103.888 ms, respectively (2.252, 2.227, and 2.078 µs/op). The controller made four switches in each phase-change run: two in the first phase, one in the LLM phase, and one in the final shift. The phase timings do not show a sustained slowdown around those switches. This evidence points to run-to-run timing variation as the explanation for the earlier 5.88 µs/op figure; it does not isolate the CPU cost of re-indexing, tree operations, or other contributors. Adaptive remains slower than direct LRU and GDSF-f1 in the five-run sample.

### Realistic-capacity Criterion timings

Executed with `cargo bench --bench eviction -- 'realistic/' --noplot` on the same host. Criterion 0.5.1 used 10 samples, 20 ms warm-up, and 100 ms requested measurement per case. Because each full-trace iteration is longer than the requested measurement period, Criterion collected 10 whole iterations per case and warned that the target time was short. These are the middle estimates from that run, including trace replay but excluding trace generation. They differ from the single-run timings above, illustrating CPU/load sensitivity.

| Workload | Policy | Time per full trace | Throughput |
|---|---|---:|---:|
| llm_mixed_100k | LRU | 79.362 ms | 1.2600 Melem/s |
| llm_mixed_100k | LFU | 160.54 ms | 622.89 Kelem/s |
| llm_mixed_100k | GDSF-f1 | 170.33 ms | 587.09 Kelem/s |
| llm_mixed_100k | GDSF-f0 | 142.29 ms | 702.81 Kelem/s |
| llm_mixed_100k | Adaptive | 631.11 ms | 158.45 Kelem/s |
| shifting_uniform_100k | LRU | 67.907 ms | 1.4726 Melem/s |
| shifting_uniform_100k | LFU | 119.72 ms | 835.27 Kelem/s |
| shifting_uniform_100k | GDSF-f1 | 81.452 ms | 1.2277 Melem/s |
| shifting_uniform_100k | GDSF-f0 | 174.66 ms | 572.54 Kelem/s |
| shifting_uniform_100k | Adaptive | 473.01 ms | 211.41 Kelem/s |
| phase_change_150k | LRU | 176.94 ms | 847.74 Kelem/s |
| phase_change_150k | LFU | 183.71 ms | 816.51 Kelem/s |
| phase_change_150k | GDSF-f1 | 132.01 ms | 1.1363 Melem/s |
| phase_change_150k | GDSF-f0 | 241.78 ms | 620.40 Kelem/s |
| phase_change_150k | Adaptive | 458.79 ms | 326.95 Kelem/s |
| size_cost_100k | LRU | 266.75 ms | 374.88 Kelem/s |
| size_cost_100k | LFU | 193.20 ms | 517.60 Kelem/s |
| size_cost_100k | GDSF-f1 | 276.22 ms | 362.02 Kelem/s |
| size_cost_100k | GDSF-f0 | 234.24 ms | 426.91 Kelem/s |
| size_cost_100k | Adaptive | 967.33 ms | 103.38 Kelem/s |

### Post-v0.2.0 Adaptive GET-path profiling and no-TTL guard · 2027-01-02

This is a **local microbenchmark**, not a new CI throughput ranking. The host was Kali Linux 7.2.15 on an Intel Core i3-1215U (8 logical CPUs), <code>rustc 1.100.1</code>, CPU governor <code>powersave</code>, initial load average <code>4.59 / 2.92 / 2.06</code>. Release binaries were pinned with <code>taskset -c 0</code>. A standalone scratch probe outside the repo preloaded 128 or 10,000 resident 64-byte values at zero cost, warmed each stage with 10,000 hits, then measured 10 policy-rotated rounds of 100,000 hits per stage. The Adaptive production policy remained **LRU** throughout because cost was zero. The probe used a constant <code>Instant</code> inside each loop to isolate cache work from clock calls, no TTL, no eviction, and no network. Times are ns/op; IQR and range expose drift.

| Resident keys | Stage | Min / median / max ns/op | IQR ns | Relative spread |
|---:|---|---:|---:|---:|
| 128 | Full <code>ServerState::get</code> LRU | 330.8 / 336.1 / 378.2 | 24.4 | 14.1% |
| 128 | Full <code>ServerState::get</code> Adaptive (active LRU) | 942.7 / 957.1 / 988.5 | 18.3 | 4.8% |
| 128 | Production <code>Cache::get</code> LRU / Adaptive | 164.2 / 164.4 medians | 8.9 / 5.6 | 8.0% / 5.2% |
| 128 | Shadow LRU <code>access</code> | 127.7 / 130.6 / 135.0 | 3.9 | 5.6% |
| 128 | All three Adaptive candidates, <code>record_read</code> | 494.9 / 509.2 / 528.5 | 16.5 | 6.6% |
| 128 | LRU / LFU / GDSF index-only <code>upsert</code> | 99.8 / 122.6 / 116.9 medians | 4.0 / 3.5 / 5.2 | 9.6% / 5.1% / 11.6% |
| 128 | <code>HashMap::get_mut</code> / uncontended mutex | 15.7 / 10.2 medians | 0.5 / 0.3 | 12.6% / 10.0% |
| 10,000 | Full <code>ServerState::get</code> LRU | 523.5 / 560.2 / 587.6 | 41.9 | 11.4% |
| 10,000 | Full <code>ServerState::get</code> Adaptive (active LRU) | 2,123.5 / 2,163.4 / 2,225.3 | 27.7 | 4.7% |
| 10,000 | Production <code>Cache::get</code> LRU / Adaptive | 272.4 / 268.2 medians | 29.1 / 23.0 | 21.1% / 26.0% |
| 10,000 | Shadow LRU <code>access</code> | 182.7 / 189.5 / 211.0 | 9.8 | 15.0% |
| 10,000 | All three Adaptive candidates, <code>record_read</code> | 1,106.9 / 1,146.8 / 1,203.9 | 32.9 | 8.5% |

These **independent timings are not additive**: different runs have different cache locality and compiler inlining. A separate 10-round pass with temporary, removed profiling accessors measured candidate LRU/LFU/GDSF medians of **136.7 / 157.3 / 159.8 ns** at 128 keys, and **233.5 / 264.0 / 272.9 ns** at 10,000 keys. The corresponding three-candidate aggregate medians were **502.1** and **1,142.7 ns**. The fixed arithmetic sentinel stayed near 0.9–1.2 ns/op but is less sensitive than the unchanged LRU path; the latter changed by several percent across sessions. At 128 keys the candidate path accounts for a large measured portion of Adaptive's ~621 ns state-level gap. The remaining difference includes extra map checks, key copies, controller counters, production/shadow interaction, and layout effects; it is **not** a profiler-assigned exclusive cost. Production index work alone was nearly equal between LRU and Adaptive, and uncontended mutex overhead was small. This does not measure contended lock waiting or RESP2/Tokio/socket cost.

Two isolated hypotheses were tested with **alternating baseline and experimental release binaries** on the same pinned core, rotating which binary ran first. Each version rebuilt the same resident set before each sample.

| Experiment and working set | Baseline median | Experiment median | Verdict |
|---|---:|---:|---|
| No-TTL candidate expiry guard, 128 keys, 10 pairs × 200,000 hits: full Adaptive GET | 959.27 ns | 933.33 ns | Kept: paired median −2.82%; all 10 pairs faster |
| Same, 128 keys: three-candidate read | 505.06 ns | 462.71 ns | Paired median −8.45% |
| Same, 128 keys: unchanged full LRU control | 340.06 ns | 350.13 ns | Control drifted +1.50% paired median |
| Same, 10,000 keys: full Adaptive GET | 1,745.60 ns | 1,693.04 ns | Kept with caution: paired median −2.06%; 8 of 10 pairs faster |
| Same, 10,000 keys: three-candidate read | 880.91 ns | 870.01 ns | Paired median −3.40% |
| Explicit candidate loop instead of <code>array::from_fn</code>, 128 keys, 5 pairs × 100,000 hits: full Adaptive GET | 935.7 ns | 936.0 ns | Reverted: no stable gain |
| Same loop, 10,000 keys: full Adaptive GET | 1,762.4 ns | 1,782.4 ns | Reverted: slower median |

The 10,000-key expiry comparison had two reversed Adaptive pairs; one sentinel sample spiked by 26.6%, so the small end-to-end gain needs confirmation on a quieter host. The 128-key candidate-path reduction was consistent in every pair; its full GET gain was also consistently positive after adjusting for the LRU control. Only the expiry guard remained. It skips <code>Candidate::expire_key</code>'s map lookup when the candidate's <code>expiring</code> count is zero; entries with TTL still take the original path. It changes neither frequency nor sequence updates nor any policy-index ordering.

Equivalence checks compared **all 35 rows and 17 non-timing columns** of the deterministic <code>cargo bench --locked --bench workloads -- --realistic</code> CSV before/after: hits, misses, evictions, logical bytes, shadow/adaptive bytes, policy switches, active policy, integer assumed cost, shadow cost, and savings all matched exactly. The seven-read synthetic Wikimedia fixture's hit-rate and TTFB-proxy summary files matched byte-for-byte. That fixture is only a format/equivalence smoke test. New candidate tests cover no-TTL victim ordering for LRU/LFU/GDSF and the exact TTL expiration boundary; the full existing test suite covers broader cost, admission, and switch behavior. No <code>SPEC.md</code> or financial-accounting formula changed.

The next measured target is the three candidate policy-index updates: each hit still changes sequence (and LFU frequency), so skipping BTree remove/reinsert merely because GDSF's **cost term** is zero would break recency tie order. Any index/layout replacement needs a differential victim-order test and alternating-binary A/B, especially after the earlier [slot-index negative result](#post-v020-lru-slot-index-experiment-not-retained). Contended lock wait and the RESP2 transport gap require a separate network profile.
