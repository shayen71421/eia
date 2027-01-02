use eia::economics::CostInput;
use eia::engine::{ENTRY_OVERHEAD, GdsfPolicy};
use eia::lease::LeaseCoordinator;
use eia::metrics;
use eia::protocol::{Frame, dispatch, run};
use eia::server::{DynPolicy, DynState};
use eia::state::ServerState;
use serde_json::Value;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

fn state() -> DynState {
    state_with_config(Default::default())
}

fn state_with_config(config: eia::state::StateConfig) -> DynState {
    let policy: DynPolicy = Box::new(GdsfPolicy::new());
    Arc::new(Mutex::new(ServerState::new(
        config,
        policy,
        LeaseCoordinator::with_seed(0),
    )))
}

#[test]
fn metrics_excludes_expired_keys_and_leases_without_a_background_worker() {
    let state = state();
    let past = Instant::now() - Duration::from_millis(10);
    {
        let mut guard = state.lock().unwrap();
        guard
            .set(
                "k".into(),
                "v".into(),
                Default::default(),
                Some(Duration::from_millis(1)),
                past,
            )
            .unwrap();
        guard.acquire("lease".into(), Some(1), past).unwrap();
    }
    let body = metrics::render(&state);
    for name in [
        "entries_current",
        "memory_bytes_current",
        "shadow_metadata_bytes_current",
        "active_leases_current",
        "pending_read_observations_current",
    ] {
        assert!(body.contains(&format!("eia_{name} 0\n")), "{name}");
    }
    assert!(body.contains("eia_expirations_total 1\n"));
}

#[test]
fn snapshots_exclude_expired_entries_without_a_background_worker() {
    for args in [
        &["INFO"][..],
        &["COST.STATS"],
        &["COST.STATS", "TOPKEYS"],
        &["COST.STATS", "CLASSES"],
    ] {
        let shared = state();
        let mut state = shared.lock().unwrap();
        state.set_class("sql", 42).unwrap();
        state
            .set(
                "expired".into(),
                "v".into(),
                eia::economics::CostInput {
                    class: Some("sql".into()),
                    ..Default::default()
                },
                Some(Duration::from_millis(1)),
                Instant::now() - Duration::from_secs(1),
            )
            .unwrap();
        let request = Frame::Array(args.iter().copied().map(Frame::bulk).collect());
        let Frame::Bulk(Some(reply)) = dispatch(&mut *state, request, "GDSF") else {
            panic!("missing snapshot for {args:?}");
        };
        let body = std::str::from_utf8(&reply).unwrap();
        match args {
            ["INFO"] => assert!(body.contains("entries:0\r\nused_memory:0\r\n")),
            ["COST.STATS"] => assert!(body.contains("\"memory_bytes\":0")),
            ["COST.STATS", "TOPKEYS"] => assert_eq!(body, "[]"),
            ["COST.STATS", "CLASSES"] => assert!(body.contains("\"entries_current\":0")),
            _ => unreachable!(),
        }
    }
}

const ROUNDS: u64 = 64;
const SIZE: u64 = (ENTRY_OVERHEAD + b"hold".len() + b"value".len()) as u64;
const COST: u64 = 7;

fn cost_input() -> CostInput {
    CostInput {
        class: Some("snapshot".into()),
        ..Default::default()
    }
}

fn assert_counters(hits: u64, misses: u64, shadow_hits: u64, shadow_misses: u64) {
    assert_eq!(hits, shadow_hits);
    assert_eq!(misses, shadow_misses);
    assert!(hits == misses || hits == misses + 1);
    assert!(hits <= ROUNDS && misses <= ROUNDS);
}

fn metrics_snapshot(state: &DynState) -> (u64, u64, u64) {
    let body = metrics::render(state);
    let metric = |name: &str| -> u64 {
        body.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
            .unwrap()
            .parse()
            .unwrap()
    };
    let entries = metric("eia_entries_current");
    let hits = metric("eia_production_hits_total");
    let misses = metric("eia_production_misses_total");
    assert!((1..=2).contains(&entries));
    assert_eq!(metric("eia_memory_bytes_current"), entries * SIZE);
    assert_counters(
        hits,
        misses,
        metric("eia_shadow_lru_hits_total"),
        metric("eia_shadow_lru_misses_total"),
    );
    let cost = metric("eia_production_cost_micro_usd_total");
    assert_eq!(cost, metric("eia_shadow_lru_cost_micro_usd_total"));
    assert_eq!(cost % COST, 0);
    assert!((misses.saturating_sub(1) * COST..=misses * COST).contains(&cost));
    assert_eq!(metric("eia_eviction_savings_micro_usd"), 0);
    assert_eq!(metric("eia_stampede_avoided_micro_usd_total"), 0);
    (entries, hits, misses)
}

fn cost_report(state: &DynState, args: &[&'static str]) -> Value {
    let request = Frame::Array(args.iter().copied().map(Frame::bulk).collect());
    let reply = {
        let mut guard = state.lock().unwrap();
        run(&mut *guard, request, "GDSF")
    };
    let Frame::Bulk(Some(body)) = reply.into_frame() else {
        panic!("expected a COST.STATS bulk reply");
    };
    serde_json::from_slice(&body).unwrap()
}

fn cost_snapshot(state: &DynState) -> (u64, u64, u64) {
    let report = cost_report(state, &["COST.STATS"]);
    let production = &report["production"];
    let shadow = &report["shadow_lru"];
    let hits = production["hits"].as_u64().unwrap();
    let misses = production["misses"].as_u64().unwrap();
    assert_counters(
        hits,
        misses,
        shadow["hits"].as_u64().unwrap(),
        shadow["misses"].as_u64().unwrap(),
    );
    let bytes = report["memory_bytes"].as_u64().unwrap();
    assert!(bytes == SIZE || bytes == 2 * SIZE);
    let reads = hits + misses;
    let ratio = |count| {
        if reads == 0 {
            0.0
        } else {
            count as f64 / reads as f64
        }
    };
    for stats in [production, shadow] {
        assert!((stats["hit_ratio"].as_f64().unwrap() - ratio(hits)).abs() < 1e-12);
        assert!((stats["miss_ratio"].as_f64().unwrap() - ratio(misses)).abs() < 1e-12);
    }
    let cost = production["estimated_cost_micro_usd"].as_u64().unwrap();
    assert_eq!(shadow["estimated_cost_micro_usd"], cost);
    assert_eq!(cost % COST, 0);
    assert!((misses.saturating_sub(1) * COST..=misses * COST).contains(&cost));
    assert_eq!(report["eviction_savings_micro_usd"], 0);
    assert_eq!(report["stampede_avoided_micro_usd"], 0);

    // Reports may describe different instants; check each independently.
    let classes = cost_report(state, &["COST.STATS", "CLASSES"]);
    let classes = classes.as_array().unwrap();
    assert_eq!(classes.len(), 1);
    let class = &classes[0];
    assert_eq!(class["name"], "snapshot");
    let entries = class["entries_current"].as_u64().unwrap();
    assert!((1..=2).contains(&entries));
    assert_eq!(class["bytes_current"], entries * SIZE);

    let top = cost_report(state, &["COST.STATS", "TOPKEYS", "2"]);
    let top = top.as_array().unwrap();
    assert!((1..=2).contains(&top.len()));
    assert_eq!(top.last().unwrap()["key"], "hold");
    if top.len() == 2 {
        assert_eq!(top[0]["key"], "flip");
    }
    for row in top {
        assert_eq!(row["accounted_size_bytes"], SIZE);
        assert_eq!(row["cost_micro_usd"], COST);
        assert_eq!(row["class"], "snapshot");
    }
    (bytes, hits, misses)
}

#[test]
fn concurrent_writes_keep_each_snapshot_consistent() {
    // Keep pending misses alive even on slow CI workers.
    let shared = state_with_config(eia::state::StateConfig {
        pending_miss_ttl: Duration::from_secs(86400),
        ..Default::default()
    });
    {
        let mut guard = shared.lock().unwrap();
        guard.set_class("snapshot", COST).unwrap();
        guard
            .set(
                "hold".into(),
                "value".into(),
                cost_input(),
                None,
                Instant::now(),
            )
            .unwrap();
    }
    assert_eq!(metrics_snapshot(&shared), (1, 0, 0));
    assert_eq!(cost_snapshot(&shared), (SIZE, 0, 0));

    thread::scope(|scope| {
        // Each round starts a new writer cycle alongside the reader. A channel
        // (rather than a repeated barrier) also lets either side fail promptly.
        let (advance, next) = mpsc::sync_channel(0);
        let writer_state = Arc::clone(&shared);
        let writer = scope.spawn(move || {
            for _ in 0..ROUNDS {
                next.recv().unwrap();
                writer_state
                    .lock()
                    .unwrap()
                    .set(
                        "flip".into(),
                        "value".into(),
                        cost_input(),
                        None,
                        Instant::now(),
                    )
                    .unwrap();
                assert_eq!(
                    writer_state
                        .lock()
                        .unwrap()
                        .get(b"flip", Instant::now())
                        .unwrap()
                        .as_deref(),
                    Some(b"value".as_slice())
                );
                assert!(writer_state.lock().unwrap().delete(b"flip", Instant::now()));
                assert_eq!(
                    writer_state
                        .lock()
                        .unwrap()
                        .get(b"flip", Instant::now())
                        .unwrap(),
                    None
                );
            }
        });
        for _ in 0..ROUNDS {
            advance.send(()).unwrap();
            metrics_snapshot(&shared);
            cost_snapshot(&shared);
        }
        writer.join().unwrap();
    });

    assert_eq!(metrics_snapshot(&shared), (1, ROUNDS, ROUNDS));
    assert_eq!(cost_snapshot(&shared), (SIZE, ROUNDS, ROUNDS));

    // Refill the last miss so the two-entry state is always observed,
    // regardless of which intermediate snapshots the reader saw.
    shared
        .lock()
        .unwrap()
        .set(
            "flip".into(),
            "value".into(),
            cost_input(),
            None,
            Instant::now(),
        )
        .unwrap();
    assert_eq!(metrics_snapshot(&shared), (2, ROUNDS, ROUNDS));
    assert_eq!(cost_snapshot(&shared), (2 * SIZE, ROUNDS, ROUNDS));
}
