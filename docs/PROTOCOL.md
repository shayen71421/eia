# EIA protocol

[README](../README.md) · [Architecture](ARCHITECTURE.md) · [Quickstart](QUICKSTART.md) · [Benchmarks](BENCHMARKS.md) · [Roadmap](ROADMAP.md) · [Contributing](../CONTRIBUTING.md) · [Original v1 spec](../SPEC.md)

EIA accepts RESP2 arrays of bulk or simple strings as commands. Command names and option flags are case-insensitive; key and value bytes are binary-safe. Replies are RESP2 simple strings (`+`), bulk strings (`$`), integers (`:`), arrays (`*`), null bulk strings (`$-1`), or `-ERR` errors. Fragmented requests and multiple pipelined requests on one connection are supported. Malformed framing receives `-ERR` and closes the connection. Array count is limited to 1,024, bulk and simple strings to 16 MiB each, nesting to 16 and each encoded command to 33 MiB including framing. Pipelined commands have independent budgets. Lengths use unsigned decimal digits with the exact `-1` sentinel for null arrays and bulk strings. Integer frames use signed 64-bit values.

Only the commands below are implemented. `COST.*` and `CACHE.LEASE.*` are **EIA extensions**, not standard Redis commands.

| Command | Reply | Notes |
|---|---|---|
| `PING [message]` | `+PONG` or bulk message | |
| `SELECT 0` | `+OK` | No-op for single-database client compatibility; other database numbers are rejected. |
| `QUIT` | `+OK`, then close | Closes only the current client connection. |
| `GET key` | bulk value or null | Lazy expiration; updates Production and Shadow observations. |
| `SET key val [EX sec \| PX ms] [CLASS name] [COST_MICROUSD n \| COST_MS n]` | `+OK` or `-ERR` | TTL must be positive. Unknown class, duplicate/conflicting options, and oversized entries fail before mutation. |
| `DEL key [key ...]` | integer deleted Production keys | Invalidates leases and Shadow entries even for absent keys. |
| `EXISTS key [key ...]` | integer count | Duplicate keys are counted separately when present. |
| `EXPIRE key seconds` | integer 1 or 0 | `seconds <= 0` deletes immediately and invalidates a lease even if key absent. |
| `TTL key` | integer seconds, `-1`, or `-2` | `-1` means no TTL; `-2` means missing or expired. Remaining seconds are rounded down. |
| `FLUSHDB` | `+OK` | Clears Production, Shadow, active leases, and pending misses. |
| `INFO` | bulk text | Includes EIA, current active policy, entry and memory summary, and `pending_read_observations`; adaptive mode adds switch count, last reason, candidate window costs, and metadata bytes. |
| `COST.CLASS.SET name micro_usd` | `+OK` or `-ERR` | Sets a class for subsequent writes. |
| `COST.CLASS.GET name` | bulk JSON or null | JSON contains `name` and `micro_usd`. |
| `COST.CLASS.LIST` | bulk JSON array | Sorted by class name. |
| `CACHE.LEASE.ACQUIRE key [timeout_ms]` | RESP2 array | `["HIT", value]`, `["LEASE", token, expires_ms]`, or `["WAIT", retry_ms]`. `expires_ms` is the granted timeout duration. |
| `CACHE.LEASE.COMMIT key token val [EX sec \| PX ms] [CLASS name] [COST_MICROUSD n \| COST_MS n]` | `+OK` or `-ERR` | Exact unexpired token required. Observed fill latency is recorded on success. |
| `CACHE.LEASE.RELEASE key token` | `+OK` or `-ERR` | Exact token required. |
| `CACHE.LEASE.STATUS key` | RESP2 array | `["NONE"]` or `["ACTIVE", remaining_ms, coalesced_waits]`; never includes token. |
| `COST.STATS` | bulk JSON | Live counters, costs, ratios, savings, and memory. Adaptive mode also reports policy, switch history, window costs, metadata bytes and `pending_misses`. The count includes ordinary GET observations plus one per active grant and can exceed `max_entries`. |
| `COST.STATS RESET` | `+OK` | Resets counters only; preserves entries, classes, active leases, and pending attribution. |
| `COST.STATS CLASSES` | bulk JSON array | Class definitions with current entry and byte usage. |
| `COST.STATS TOPKEYS [limit]` | bulk JSON array | Default 10; sorted by entry cost descending, then key ascending. |

**Lease accounting:** `coalesced_waits` counts every `WAIT` reply, including repeated retries on one connection. The preserved v1 `stampede_avoided_micro_usd` field is a **WAIT-reply-weighted estimate**, calculated on a successful commit as WAIT replies × committed entry cost; it is not measured prevented fill expenditure. The additive `contended_lease_commits` JSON field and `eia_contended_lease_commits_total` Prometheus counter each count a successful lease commit that saw at least one WAIT. They do not identify unique clients or count actual prevented fills; aborted, expired, and invalidated leases do not increment them. `COST.STATS RESET` clears these counters while preserving active leases and entries.

Lease timeouts and retry intervals must be positive milliseconds within the signed 64-bit range. Invalid timeouts fail even on a HIT or WAIT. The server rejects new grants once it exhausts the RESP2 token range. Each such refusal replies `ERR lease token exhausted` and adds one to `lease_token_refusals` in `COST.STATS` and to `eia_lease_token_refusals_total` in `/metrics`; a HIT, a LEASE, a WAIT, or an invalid timeout does not. Clients must preserve exact integers when returning tokens. Floating-point conversion can lose precision. If the cache runs out of internal sequence IDs, `GET` and a `CACHE.LEASE.ACQUIRE` hit on a resident key reply `ERR sequence id exhausted` instead of reporting a miss; the entry and its eviction order are unchanged. The CLI requires `--max-entries` of at least 1 and `--max-bytes` of at least 64.

Costs are unsigned integer micro-USD. `COST_MS` is telemetry only unless `--ms-to-microusd` supplies a conversion rate. An explicit `COST_MICROUSD` overrides a class amount, while a named class must still exist. AUTO_COST is implicit for lease commits with no resolving cost input; it is observed fill latency, not pure compute time. Duplicate cost flags are rejected.

`COST.STATS` returns exact integer `*_micro_usd` values alongside decimal USD strings. Ratios are computed for presentation and are `0.0` when their denominator is zero. `TOPKEYS` renders binary keys with lossy UTF-8 replacement in JSON; storage and RESP key matching remain binary-safe.

The metrics listener accepts `GET /metrics` over HTTP/1.0 or HTTP/1.1 and returns Prometheus `text/plain; version=0.0.4`. HTTP/1.1 requires exactly one nonempty Host field. Other valid paths return 404. The request line, header fields and terminating blank line together must fit in 8 KiB and arrive within 2 seconds. Malformed or oversized headers return 400.

`pending_read_observations` in `INFO` and the gauge `eia_pending_read_observations_current` in `/metrics` report one number, in every policy mode: the reads that missed in Production and still wait for a fill. A key has at most one, from its last missed `GET` or from its lease grant. It ends when the key is written or deleted, when its lease is released or runs out, after `--pending-miss-ttl-ms` for a `GET`, or on `FLUSHDB`. At most `max_entries` of them come from `GET`, where a new one replaces the oldest; one per lease grant comes on top, so the total can exceed `max_entries`. `COST.STATS RESET` leaves it alone. In adaptive mode it equals `pending_misses` in `COST.STATS`.

**Verified with `redis-cli 8.0.6`:** `HELLO 3`, `CLIENT SETINFO LIB-NAME redis-cli`, and `COMMAND DOCS` each receive `-ERR unknown command`. The same TCP connection remains usable: subsequent `PING` and `GET` succeed; `redis-cli` printed no stderr warning and exited 0. `QUIT` is currently outside EIA's command subset. A raw RESP2 `QUIT` receives `-ERR unknown command`, and a following `PING` on that socket still receives `+PONG`. In stdin mode, `redis-cli` exits on `QUIT` without printing a reply; a one-shot `redis-cli QUIT` prints `ERR unknown command` and exits 0.

Server flags include `--eviction-policy gdsf|lru|adaptive`. Adaptive starts with LRU and requires `--initial-freq 1`. Its `--adaptive-window-ops` default is 2000 (positive), `--adaptive-cooldown-ops` default is 1000, and `--adaptive-min-gain-bps` default is 300 (range 0–10000). Adaptive `/metrics` adds `eia_active_policy{policy="..."}`, `eia_adaptive_last_switch_info{reason="..."}` (bounded reason codes), `eia_active_policy_switches_total`, `eia_adaptive_metadata_bytes_current`, `eia_adaptive_production_window_cost_micro_usd`, and gauges `eia_adaptive_lru_window_cost_micro_usd`, `eia_adaptive_lfu_window_cost_micro_usd`, and `eia_adaptive_gdsf_f1_window_cost_micro_usd`. All financial gauges are integer micro-USD.
