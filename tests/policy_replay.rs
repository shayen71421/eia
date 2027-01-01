use bytes::Bytes;
use eia::economics::{Cost, CostInput};
use eia::engine::{
    AdaptivePolicy, Cache, CacheConfig, EvictionPolicy, GdsfPolicy, PolicyKind, PutOptions,
};
use eia::lease::LeaseCoordinator;
use eia::state::{ServerState, StateConfig};
use std::time::{Duration, Instant};

fn config(window: u64) -> StateConfig {
    StateConfig {
        cache: CacheConfig {
            max_entries: 2,
            max_bytes: 4096,
        },
        adaptive_window_ops: window,
        adaptive_cooldown_ops: 0,
        ..Default::default()
    }
}

fn state<P: EvictionPolicy>(cfg: StateConfig, policy: P) -> ServerState<P> {
    ServerState::new(cfg, policy, LeaseCoordinator::with_seed(0))
}

fn write<P: EvictionPolicy>(s: &mut ServerState<P>, key: u8, size: usize, cost: u64, now: Instant) {
    s.set(
        Bytes::copy_from_slice(&[key]),
        Bytes::from(vec![b'x'; size]),
        CostInput {
            explicit_micro_usd: Some(cost),
            ..Default::default()
        },
        None,
        now,
    )
    .unwrap();
}

fn prefill<P: EvictionPolicy>(s: &mut ServerState<P>, now: Instant) {
    // GDSF keeps a and c. LRU keeps b and c.
    for (key, cost) in [(b'a', 100), (b'b', 1), (b'c', 200)] {
        write(s, key, 1, cost, now);
    }
}

#[test]
fn shadow_refills_a_production_hit_only_once() {
    let now = Instant::now();
    let mut s = state(config(100), GdsfPolicy::new());
    prefill(&mut s, now);
    assert!(s.expire(b"a", 5, now).unwrap());
    for _ in 0..10 {
        assert!(s.get(b"a", now + Duration::from_secs(1)).unwrap().is_some());
    }
    let stats = s.stats();
    assert_eq!(stats.production_hits, 10);
    assert_eq!((stats.shadow_lru_misses, stats.shadow_lru_hits), (1, 9));
    assert_eq!(stats.shadow_lru_cost_micro_usd, 100);
    assert!(!s.shadow().contains(b"b"));
    assert_eq!(
        s.shadow().expiration(b"a"),
        Some(now + Duration::from_secs(5))
    );
}

#[test]
fn shadow_hit_keeps_size_and_deadline_until_a_direct_overwrite() {
    let now = Instant::now();
    let mut s = state(config(100), GdsfPolicy::new());
    prefill(&mut s, now);
    let original_bytes = s.shadow().bytes_used();
    assert!(!s.expire(b"b", 5, now).unwrap());
    assert!(s.get(b"b", now).unwrap().is_none());
    write(&mut s, b'b', 9, 10, now);
    assert_eq!(s.shadow().bytes_used(), original_bytes);
    assert_eq!(
        s.shadow().expiration(b"b"),
        Some(now + Duration::from_secs(5))
    );
    write(&mut s, b'b', 4, 20, now);
    assert_eq!(s.shadow().bytes_used(), original_bytes + 3);
    assert_eq!(s.shadow().expiration(b"b"), None);
    assert_eq!(s.stats().shadow_lru_cost_micro_usd, 0);
    assert_eq!(s.stats().production_cost_micro_usd, 10);
}

// Each standalone cache decides for itself whether to load and pay for the value.
// Compare after each read, including the closing read of a single adaptive window.
fn replay(
    cfg: StateConfig,
    keys: &[u8],
    sizes_and_costs: &[(usize, u64)],
) -> ServerState<AdaptivePolicy> {
    let now = Instant::now();
    assert!(keys.len() as u64 <= cfg.adaptive_window_ops);
    let mut adaptive = state(cfg, AdaptivePolicy::new());
    let mut gdsf = state(cfg, GdsfPolicy::new());
    let mut references = PolicyKind::ALL.map(|kind| Cache::new(cfg.cache, kind.new_policy()));
    let mut costs = [0u128; 3];
    let mut lru_misses = 0;
    for (i, &key) in keys.iter().enumerate() {
        let (size, cost) = sizes_and_costs[(key - b'a') as usize];
        for kind in PolicyKind::ALL {
            let cache = &mut references[kind.index()];
            if cache.get(&[key], now).unwrap().is_none() {
                costs[kind.index()] += u128::from(cost);
                if kind == PolicyKind::Lru {
                    lru_misses += 1;
                }
                cache
                    .put_at(
                        Bytes::copy_from_slice(&[key]),
                        Bytes::from(vec![b'x'; size]),
                        PutOptions {
                            cost: Cost { micro_usd: cost },
                            ..Default::default()
                        },
                        now,
                    )
                    .unwrap();
            }
        }
        if gdsf.get(&[key], now).unwrap().is_none() {
            write(&mut gdsf, key, size, cost, now);
        }
        if adaptive.get(&[key], now).unwrap().is_none() {
            write(&mut adaptive, key, size, cost, now);
        }
        let step = i + 1;
        let controller = adaptive.adaptive().unwrap();
        let candidate_costs = if step as u64 == cfg.adaptive_window_ops {
            controller.last_window_costs()
        } else {
            controller.window_costs()
        };
        assert_eq!(candidate_costs, costs, "candidate costs at read {step}");
        let lru_cost = costs[PolicyKind::Lru.index()];
        let gdsf_cost = costs[PolicyKind::Gdsf.index()];
        let gdsf_stats = gdsf.stats();
        let adaptive_stats = adaptive.stats();
        for stats in [&gdsf_stats, &adaptive_stats] {
            assert_eq!(
                stats.shadow_lru_cost_micro_usd, lru_cost,
                "shadow cost at read {step}"
            );
            assert_eq!(
                stats.shadow_lru_misses, lru_misses,
                "shadow misses at read {step}"
            );
        }
        assert_eq!(gdsf_stats.production_cost_micro_usd, gdsf_cost);
        assert_eq!(
            gdsf_stats.eviction_savings_micro_usd,
            lru_cost as i128 - gdsf_cost as i128
        );
        assert_eq!(adaptive_stats.production_cost_micro_usd, lru_cost);
        assert_eq!(
            gdsf.shadow().bytes_used(),
            references[PolicyKind::Lru.index()].bytes_used(),
            "shadow occupancy at read {step}"
        );
    }
    adaptive
}

#[test]
fn filling_a_candidate_miss_prevents_switch_to_a_costlier_policy() {
    let s = replay(config(5), b"abcba", &[(1, 3), (1, 1), (1, 3)]);
    let controller = s.adaptive().unwrap();
    assert_eq!(controller.last_window_costs(), [10, 10, 11]);
    assert_eq!(controller.switches(), 0);
    assert_eq!(s.cache().policy().kind(), PolicyKind::Lru);
}

#[test]
fn production_fill_keeps_the_frequency_of_a_simulated_hit() {
    let s = replay(config(100), b"aabcadea", &[(1, 1); 5]);
    assert_eq!(
        s.adaptive().unwrap().window_costs()[PolicyKind::Lfu.index()],
        5
    );
}

#[test]
fn mixed_sizes_and_costs_match_standalone_replays_at_both_limits() {
    let catalog = [(1, 100), (72, 1), (30, 5), (128, 2), (16, 900), (3, 0)];
    for (max_entries, max_bytes) in [(3, 4096), (6, 315)] {
        let mut cfg = config(100);
        cfg.cache = CacheConfig {
            max_entries,
            max_bytes,
        };
        replay(cfg, b"abacdabecafaeddcbddefbafcbeadbacfa", &catalog);
    }
}

#[test]
fn positive_expire_applies_to_simulator_only_keys() {
    let now = Instant::now();
    let later = now + Duration::from_secs(2);
    let mut gdsf = state(config(100), GdsfPolicy::new());
    prefill(&mut gdsf, now);
    assert!(gdsf.shadow().contains(b"b"));
    assert!(!gdsf.expire(b"b", 1, now).unwrap());
    assert!(gdsf.get(b"b", later).unwrap().is_none());
    assert_eq!(gdsf.stats().shadow_lru_misses, 1);

    let mut adaptive = state(config(100), AdaptivePolicy::new());
    prefill(&mut adaptive, now);
    assert!(!adaptive.expire(b"a", 1, now).unwrap());
    assert!(adaptive.get(b"a", later).unwrap().is_none());
    write(&mut adaptive, b'a', 1, 100, later);
    assert_eq!(adaptive.adaptive().unwrap().window_costs(), [100; 3]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TraceOp {
    ReadFill,
    Write,
    Delete,
    Expire,
}

fn replay_short_trace(trace: &[(TraceOp, u8)], max_entries: usize, key_costs: [u64; 2]) {
    // One window covers every read in the trace; writes and removals do not
    // count as reads. Positive expiry crosses its deadline in two logical ticks.
    let window = trace
        .iter()
        .filter(|(op, _)| *op == TraceOp::ReadFill)
        .count()
        .max(1) as u64;
    let mut cfg = config(window);
    cfg.cache.max_entries = max_entries;
    let mut adaptive = state(cfg, AdaptivePolicy::new());
    let mut references = PolicyKind::ALL.map(|kind| Cache::new(cfg.cache, kind.new_policy()));
    let mut costs = [0u128; 3];
    let mut hits = [0u64; 3];
    let mut reads = 0;
    let start = Instant::now();
    for (step, &(op, key)) in trace.iter().enumerate() {
        let now = start + Duration::from_secs(step as u64);
        let cost = key_costs[(key - b'a') as usize];
        let deadline = now + Duration::from_secs(2);
        let outcome = match op {
            TraceOp::ReadFill => {
                reads += 1;
                let hit = adaptive.get(&[key], now).unwrap().is_some();
                if !hit {
                    write(&mut adaptive, key, 1, cost, now);
                }
                hit
            }
            TraceOp::Write => {
                write(&mut adaptive, key, 1, cost, now);
                true
            }
            TraceOp::Delete => adaptive.delete(&[key], now),
            TraceOp::Expire => adaptive.expire(&[key], 2, now).unwrap(),
        };
        for kind in PolicyKind::ALL {
            let i = kind.index();
            let cache = &mut references[i];
            let result = match op {
                TraceOp::ReadFill => {
                    let hit = cache.get(&[key], now).unwrap().is_some();
                    if hit {
                        hits[i] += 1;
                    } else {
                        costs[i] += u128::from(cost);
                    }
                    hit
                }
                TraceOp::Write => true,
                TraceOp::Delete => cache.delete(&[key], now).is_some(),
                TraceOp::Expire => cache.set_expiration(&[key], now, deadline),
            };
            if op == TraceOp::Write || (op == TraceOp::ReadFill && !result) {
                cache
                    .put_at(
                        Bytes::copy_from_slice(&[key]),
                        Bytes::from_static(b"x"),
                        PutOptions {
                            cost: Cost { micro_usd: cost },
                            ..Default::default()
                        },
                        now,
                    )
                    .unwrap();
            }
            if kind == PolicyKind::Lru {
                assert_eq!(outcome, result, "{trace:?}, step {step}");
            }
        }
        let controller = adaptive.adaptive().unwrap();
        let closed = reads == window;
        let candidate_costs = if closed {
            controller.last_window_costs()
        } else {
            controller.window_costs()
        };
        // With positive costs, comparison after every read distinguishes an
        // observed hit (no cost) from a miss (the key's exact integer cost).
        assert_eq!(candidate_costs, costs, "{trace:?}, step {step}");
        let production_cost = if closed {
            controller.last_production_window_cost()
        } else {
            controller.production_window_cost()
        };
        assert_eq!(production_cost, costs[0], "{trace:?}, step {step}");
        assert_eq!(controller.window_ops(), if closed { 0 } else { reads });
        assert_eq!(controller.pending_count(), 0);
        assert_eq!(controller.switches(), 0, "{trace:?}, step {step}");
        assert_eq!(adaptive.cache().policy().kind(), PolicyKind::Lru);
        let stats = adaptive.stats();
        assert_eq!(stats.production_hits, hits[0]);
        assert_eq!(stats.shadow_lru_hits, hits[0]);
        assert_eq!(stats.production_misses, reads - hits[0]);
        assert_eq!(stats.shadow_lru_misses, reads - hits[0]);
        assert_eq!(stats.production_cost_micro_usd, costs[0]);
        assert_eq!(stats.shadow_lru_cost_micro_usd, costs[0]);
        for &k in b"ab" {
            assert_eq!(
                adaptive.ttl(&[k], now),
                references[0].ttl(&[k], now),
                "{trace:?}, step {step}, TTL of {k}"
            );
        }
    }
}

#[test]
fn bounded_two_key_traces_match_standalone_policies() {
    // Exhaust all 8^4 traces over two keys and four operations, at capacities
    // that hold either one or both keys, with positive and zero costs. No sleeps.
    const OPS: [TraceOp; 4] = [
        TraceOp::ReadFill,
        TraceOp::Write,
        TraceOp::Delete,
        TraceOp::Expire,
    ];
    for encoded in 0..8usize.pow(4) {
        let mut digits = encoded;
        let trace: [(TraceOp, u8); 4] = std::array::from_fn(|_| {
            let digit = digits % 8;
            digits /= 8;
            (OPS[digit / 2], b'a' + (digit % 2) as u8)
        });
        for max_entries in [1, 2] {
            for costs in [[3, 17], [0, 0]] {
                replay_short_trace(&trace, max_entries, costs);
            }
        }
    }
}

#[test]
fn short_windows_choose_cheaper_policy_and_leave_zero_cost_lru() {
    // Two keys cannot distinguish eviction victims at the capacities above.
    // A third key makes GDSF win on cost and creates a deterministic tie with LFU.
    for (keys, expected_costs, winner) in [
        (b"abca".as_slice(), [202, 202, 102], PolicyKind::Gdsf),
        (b"aabca".as_slice(), [202, 102, 102], PolicyKind::Lfu),
    ] {
        let cfg = config(keys.len() as u64);
        let s = replay(cfg, keys, &[(1, 100), (1, 1), (1, 1)]);
        let controller = s.adaptive().unwrap();
        assert_eq!(controller.last_window_costs(), expected_costs);
        assert_eq!(controller.switches(), 1);
        assert_eq!(s.cache().policy().kind(), winner);

        let s = replay(cfg, keys, &[(1, 0); 3]);
        let controller = s.adaptive().unwrap();
        assert_eq!(controller.last_window_costs(), [0; 3]);
        assert_eq!(controller.switches(), 0);
        assert_eq!(s.cache().policy().kind(), PolicyKind::Lru);
    }
}
