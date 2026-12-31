use bytes::Bytes;
use eia::economics::CostInput;
use eia::engine::{AdaptivePolicy, Cache, CacheConfig, EvictionPolicy, PolicyKind, PutOptions};
use eia::lease::LeaseCoordinator;
use eia::state::{AcquireResult, ServerState, StateConfig};
use std::time::{Duration, Instant};

fn state(window: u64, cooldown: u64, gain: u16) -> ServerState<AdaptivePolicy> {
    ServerState::new(
        StateConfig {
            cache: CacheConfig {
                max_entries: 4,
                max_bytes: 4096,
            },
            adaptive_window_ops: window,
            adaptive_cooldown_ops: cooldown,
            adaptive_min_gain_bps: gain,
            ..Default::default()
        },
        AdaptivePolicy::new(),
        LeaseCoordinator::with_seed(0),
    )
}
fn read_fill(s: &mut ServerState<AdaptivePolicy>, key: &str, cost: u64, now: Instant) -> bool {
    if s.get(key.as_bytes(), now).unwrap().is_none() {
        s.set(
            Bytes::copy_from_slice(key.as_bytes()),
            Bytes::from_static(b"v"),
            CostInput {
                explicit_micro_usd: Some(cost),
                ..Default::default()
            },
            None,
            now,
        )
        .unwrap();
        true
    } else {
        false
    }
}
#[test]
fn switches_to_gdsf_and_preserves_accounting() {
    let mut s = state(20, 20, 300);
    let now = Instant::now();
    let mut expected_cost = 0u128;
    for i in 0..500 {
        let (key, cost) = if i % 5 == 0 {
            ("expensive".to_owned(), 50_000)
        } else {
            (format!("cheap:{}", i % 9), 1)
        };
        if read_fill(&mut s, &key, cost, now) {
            expected_cost += cost as u128;
        }
    }
    assert_eq!(s.cache().policy().kind(), PolicyKind::Gdsf);
    assert!(s.adaptive().unwrap().switches() > 0);
    let bytes: usize = s.cache().entries().map(|e| e.accounted_size_bytes).sum();
    assert_eq!(bytes, s.cache().bytes_used());
    assert_eq!(s.cache().entry_count(), s.cache().entries().count());
    assert_eq!(s.stats().production_cost_micro_usd, expected_cost);
}
#[test]
fn switches_back_to_lru_on_uniform_cost_shift() {
    let mut s = state(40, 40, 300);
    let now = Instant::now();
    for i in 0..500 {
        let (key, cost) = if i % 5 == 0 {
            ("expensive".to_owned(), 50_000)
        } else {
            (format!("cheap:{}", i % 9), 1)
        };
        read_fill(&mut s, &key, cost, now);
    }
    assert_eq!(s.cache().policy().kind(), PolicyKind::Gdsf);
    for phase in 0..8 {
        for i in 0..100 {
            let key = format!("uniform:{}", phase * 4 + i % 4);
            read_fill(&mut s, &key, 100, now);
        }
    }
    assert_eq!(s.cache().policy().kind(), PolicyKind::Lru);
    assert!(s.adaptive().unwrap().switches() >= 2);
}
#[test]
fn equal_cost_and_cooldown_avoid_thrashing() {
    let mut s = state(10, 100, 300);
    let now = Instant::now();
    for i in 0..50 {
        read_fill(&mut s, &format!("key:{}", i % 4), 100, now);
    }
    assert_eq!(s.adaptive().unwrap().switches(), 0);
    s.reset_stats();
    assert_eq!(s.cache().entry_count(), 4);
    assert_eq!(
        s.cache().bytes_used(),
        s.cache()
            .entries()
            .map(|e| e.accounted_size_bytes)
            .sum::<usize>()
    );
}

#[test]
fn rebuild_preserves_resident_values_cost_frequency_ttl_and_bytes() {
    let now = Instant::now();
    let deadline = now + Duration::from_secs(60);
    let mut cache = Cache::new(
        CacheConfig {
            max_entries: 8,
            max_bytes: 4096,
        },
        AdaptivePolicy::new(),
    );
    for (key, cost) in [("a", 3), ("b", 70), ("c", 1)] {
        cache
            .put_at(
                Bytes::from(key),
                Bytes::from(format!("value-{key}")),
                PutOptions {
                    cost: eia::economics::Cost { micro_usd: cost },
                    expires_at: Some(deadline),
                    ..Default::default()
                },
                now,
            )
            .unwrap();
    }
    cache.get(b"b", now).unwrap();
    let snapshot = |cache: &Cache<AdaptivePolicy>| {
        let mut rows: Vec<_> = cache
            .entries()
            .map(|e| {
                (
                    e.key.clone(),
                    e.value.clone(),
                    e.cost.micro_usd,
                    e.access_count,
                    e.expires_at,
                    e.accounted_size_bytes,
                    e.seq_id,
                )
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    };
    let before = snapshot(&cache);
    let bytes = cache.bytes_used();
    for kind in [PolicyKind::Gdsf, PolicyKind::Lfu, PolicyKind::Lru] {
        assert!(cache.switch_adaptive(kind));
        assert_eq!(snapshot(&cache), before);
        assert_eq!(cache.bytes_used(), bytes);
        assert_eq!(cache.entry_count(), 3);
    }
}

#[test]
fn reset_keeps_active_lease_and_adaptive_fields() {
    let mut s = state(10, 10, 300);
    let now = Instant::now();
    let token = match s
        .acquire(Bytes::from_static(b"pending"), None, now)
        .unwrap()
    {
        AcquireResult::Lease { token, .. } => token,
        other => panic!("unexpected {other:?}"),
    };
    s.set(
        Bytes::from_static(b"resident"),
        Bytes::from_static(b"v"),
        CostInput {
            explicit_micro_usd: Some(7),
            ..Default::default()
        },
        None,
        now,
    )
    .unwrap();
    s.reset_stats();
    assert_eq!(s.cache().entry_count(), 1);
    assert_eq!(s.active_lease_count(), 1);
    assert!(matches!(
        s.status(b"pending", now),
        eia::lease::LeaseStatus::Active { .. }
    ));
    let value = eia::economics::stats::state_json(&s, "ADAPTIVE");
    assert_eq!(value["adaptive"]["active_policy"], "LRU");
    assert_eq!(value["adaptive"]["switches_total"], 0);
    assert_eq!(value["production"]["hits"], 0);
    s.commit(
        Bytes::from_static(b"pending"),
        token,
        Bytes::from_static(b"filled"),
        CostInput {
            explicit_micro_usd: Some(9),
            ..Default::default()
        },
        None,
        now,
    )
    .unwrap();
    assert_eq!(s.cache().entry_count(), 2);
}

#[test]
fn candidate_lru_matches_shadow_attribution_and_pending_is_bounded() {
    let mut s = state(10_000, 1000, 300);
    let now = Instant::now();
    for i in 0..30 {
        assert!(
            s.get(format!("missing:{i}").as_bytes(), now)
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(s.adaptive().unwrap().pending_count(), 4);
    for i in 0..100 {
        let key = format!("key:{}", i % 9);
        read_fill(&mut s, &key, if i % 3 == 0 { 500 } else { 2 }, now);
    }
    assert_eq!(
        s.adaptive().unwrap().window_costs()[0],
        s.stats().shadow_lru_cost_micro_usd
    );
    s.sweep_expired(now + Duration::from_secs(31));
    assert_eq!(s.adaptive().unwrap().pending_count(), 0);
    s.flush_db();
    assert_eq!(s.adaptive().unwrap().metadata_bytes(), 0);
    assert_eq!(s.adaptive().unwrap().window_ops(), 0);
}

#[test]
fn adaptive_cli_info_and_metrics_expose_state() {
    use clap::Parser;
    let cli = eia::config::Cli::try_parse_from([
        "eia",
        "--eviction-policy",
        "adaptive",
        "--adaptive-window-ops",
        "40",
        "--adaptive-cooldown-ops",
        "20",
        "--adaptive-min-gain-bps",
        "500",
    ])
    .unwrap();
    assert_eq!(cli.state_config().adaptive_window_ops, 40);
    assert_eq!(cli.state_config().adaptive_cooldown_ops, 20);
    assert_eq!(cli.state_config().adaptive_min_gain_bps, 500);
    assert!(eia::config::Cli::try_parse_from(["eia", "--adaptive-window-ops", "0"]).is_err());
    assert!(eia::config::Cli::try_parse_from(["eia", "--adaptive-min-gain-bps", "10001"]).is_err());
    let policy: Box<dyn EvictionPolicy + Send> = Box::new(AdaptivePolicy::new());
    let mut state = ServerState::new(cli.state_config(), policy, LeaseCoordinator::with_seed(0));
    let info = eia::protocol::dispatch(
        &mut state,
        eia::protocol::Frame::Array(vec![eia::protocol::Frame::bulk("INFO")]),
        "ADAPTIVE",
    );
    let eia::protocol::Frame::Bulk(Some(info)) = info else {
        panic!("expected bulk INFO")
    };
    let text = String::from_utf8(info.to_vec()).unwrap();
    assert!(text.contains("policy:LRU\r\n"));
    assert!(text.contains("adaptive_switches_total:0\r\n"));
    let shared: eia::server::DynState = std::sync::Arc::new(std::sync::Mutex::new(state));
    let metrics = eia::metrics::render(&shared);
    assert!(metrics.contains("eia_active_policy{policy=\"LRU\"} 1\n"));
    assert!(metrics.contains("eia_active_policy_switches_total 0\n"));
    assert!(metrics.contains("eia_adaptive_gdsf_f1_window_cost_micro_usd 0\n"));
}

fn play_gain_window(s: &mut ServerState<AdaptivePolicy>, start: usize, now: Instant) {
    for i in start..start + 20 {
        if i % 5 == 0 {
            read_fill(s, "expensive", 100, now);
        } else {
            read_fill(s, &format!("cheap:{}", i % 9), 10, now);
        }
    }
}

fn assert_adaptive_window(
    state: &ServerState<AdaptivePolicy>,
    active: PolicyKind,
    switches: u64,
    expected_gdsf_cost: u128,
) {
    let controller = state.adaptive().unwrap();
    assert_eq!(controller.last_production_window_cost(), 560);
    assert_eq!(
        controller.last_window_costs()[PolicyKind::Gdsf.index()],
        expected_gdsf_cost,
    );
    assert_eq!(state.cache().policy().kind(), active);
    assert_eq!(controller.switches(), switches);
}

#[test]
fn gain_threshold_distinguishes_adjacent_basis_points() {
    let now = Instant::now();
    // Saving 300 of 560 micro-USD is between 5357 and 5358 basis points.
    let mut below_threshold = state(20, 0, 5358);
    play_gain_window(&mut below_threshold, 0, now);
    assert_adaptive_window(&below_threshold, PolicyKind::Lru, 0, 260);

    let mut meets_threshold = state(20, 0, 5357);
    play_gain_window(&mut meets_threshold, 0, now);
    assert_adaptive_window(&meets_threshold, PolicyKind::Gdsf, 1, 260);
}

#[test]
fn qualifying_gain_waits_until_the_cooldown_boundary() {
    let now = Instant::now();
    let mut s = state(20, 40, 5000);
    play_gain_window(&mut s, 0, now);
    // The first full window already saves more than 5000 basis points.
    assert_adaptive_window(&s, PolicyKind::Lru, 0, 260);

    play_gain_window(&mut s, 20, now);
    assert_adaptive_window(&s, PolicyKind::Gdsf, 1, 160);
}

#[test]
fn switch_reason_counts_reads_while_evaluation_waits_for_a_fill() {
    let mut s = state(2, 0, 300);
    let now = Instant::now();
    // The fifth write evicts a in production LRU, while GDSF keeps it.
    for (key, cost) in [("a", 100), ("b", 1), ("c", 2), ("d", 3), ("e", 4)] {
        s.set(
            Bytes::from(key),
            Bytes::from("v"),
            CostInput {
                explicit_micro_usd: Some(cost),
                ..Default::default()
            },
            None,
            now,
        )
        .unwrap();
    }
    assert_eq!(s.get(b"x", now).unwrap(), None);
    assert_eq!(s.get(b"y", now).unwrap(), None);
    assert!(read_fill(&mut s, "a", 100, now));
    assert_eq!(s.cache().policy().kind(), PolicyKind::Gdsf);
    assert!(s.adaptive().unwrap().last_reason().contains("over 3 reads"));
}

#[test]
fn pending_fills_charge_the_window_where_their_cost_becomes_known() {
    let now = Instant::now();
    let ttl = Duration::from_secs(60);
    let fill = |s: &mut ServerState<AdaptivePolicy>, key: &'static str, cost| {
        s.set(
            Bytes::from(key),
            Bytes::from(key),
            CostInput {
                explicit_micro_usd: Some(cost),
                ..Default::default()
            },
            Some(ttl),
            now,
        )
        .unwrap();
    };
    let check = |s: &ServerState<AdaptivePolicy>, last, current, pending| {
        let a = s.adaptive().unwrap();
        assert_eq!(a.window_ops(), 0);
        assert_eq!(a.pending_count(), pending);
        assert_eq!(a.last_window_costs(), [last; 3]);
        assert_eq!(a.last_production_window_cost(), last);
        assert_eq!(a.window_costs(), [current; 3]);
        assert_eq!(a.production_window_cost(), current);
    };

    let keys = [("a", 17_u64), ("b", 53_u64)];
    for [(first, first_cost), (second, second_cost)] in [keys, [keys[1], keys[0]]] {
        for both_late in [false, true] {
            let mut s = state(2, 0, 300);
            assert_eq!(s.get(b"a", now).unwrap(), None);
            assert_eq!(s.get(b"b", now).unwrap(), None);
            let a = s.adaptive().unwrap();
            assert_eq!(a.window_ops(), 2);
            assert_eq!(a.pending_count(), 2);
            assert_eq!(a.window_costs(), [0; 3]);
            assert_eq!(a.production_window_cost(), 0);

            // An unrelated write can close the window before either fill.
            // Otherwise the first fill is charged just before evaluation.
            if both_late {
                fill(&mut s, "other", 99);
                check(&s, 0, 0, 2);
            }
            let last = if both_late { 0 } else { u128::from(first_cost) };
            let current = u128::from(first_cost) - last;
            fill(&mut s, first, first_cost);
            check(&s, last, current, 1);
            fill(&mut s, second, second_cost);
            let current = current + u128::from(second_cost);
            check(&s, last, current, 0);
            assert_eq!(s.stats().production_cost_micro_usd, 70);

            // Resetting stats keeps both adaptive windows and the resident entries.
            let bytes = s.cache().bytes_used();
            s.reset_stats();
            assert_eq!(s.stats().production_cost_micro_usd, 0);
            check(&s, last, current, 0);
            assert_eq!(s.cache().bytes_used(), bytes);
            for (key, cost) in keys {
                let entry = s.cache().peek(key.as_bytes()).unwrap();
                assert_eq!(entry.value, key);
                assert_eq!(entry.cost.micro_usd, cost);
                assert_eq!(entry.expires_at, Some(now + ttl));
            }

            // Two hits seal the new window without charging either fill again.
            for (key, _) in keys {
                assert_eq!(s.get(key.as_bytes(), now).unwrap(), Some(Bytes::from(key)));
            }
            check(&s, current, 0, 0);
        }
    }
}
