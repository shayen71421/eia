use bytes::Bytes;
use eia::economics::Cost;
use eia::engine::{
    Cache, CacheConfig, Entry, EvictionPolicy, GdsfPolicy, PRIORITY_SCALE, PutOptions, entry_size,
    gdsf_priority,
};
use std::time::Instant;

fn b(s: &str) -> Bytes {
    Bytes::copy_from_slice(s.as_bytes())
}
fn cache(entries: usize, initial: u32) -> Cache<GdsfPolicy> {
    Cache::with_initial_freq(
        CacheConfig {
            max_entries: entries,
            max_bytes: 10000,
        },
        GdsfPolicy::new(),
        initial,
    )
}
fn put(c: &mut Cache<GdsfPolicy>, k: &str, v: &str, cost: u64) -> Vec<eia::engine::Entry> {
    c.put(
        b(k),
        b(v),
        PutOptions {
            cost: Cost { micro_usd: cost },
            ..Default::default()
        },
    )
    .unwrap()
}

fn entry(key: &str, cost: u64, seq_id: u128) -> Entry {
    let key = b(key);
    let value = b("x");
    Entry {
        accounted_size_bytes: entry_size(&key, &value),
        key,
        value,
        cost: Cost { micro_usd: cost },
        class: None,
        supplied_ms: None,
        observed_fill_ms: None,
        expires_at: None,
        access_count: 1,
        seq_id,
    }
}

#[test]
fn expensive_small_survives_cheap_large() {
    let mut c = cache(2, 1);
    put(&mut c, "exp", "x", 1000);
    put(&mut c, "cheap", &"y".repeat(500), 1);
    assert_eq!(put(&mut c, "new", "z", 100)[0].key, b("cheap"));
    assert!(c.peek(b"exp").is_some());
}

#[test]
fn equal_scores_evict_oldest_and_access_refreshes_tie() {
    let mut c = cache(2, 0);
    put(&mut c, "a", "x", 5);
    put(&mut c, "b", "x", 5);
    assert_eq!(put(&mut c, "c", "x", 5)[0].key, b("a"));
    let mut c = cache(2, 1);
    put(&mut c, "a", "x", 0);
    put(&mut c, "b", "x", 0);
    c.get(b"a", Instant::now()).unwrap();
    assert_eq!(put(&mut c, "c", "x", 0)[0].key, b("b"));
}

#[test]
fn frequency_scaling_and_hot_cheap_vs_cold_expensive() {
    let mut c = cache(2, 1);
    put(&mut c, "cheap", "x", 2);
    put(&mut c, "exp", "x", 5);
    for _ in 0..3 {
        c.get(b"cheap", Instant::now()).unwrap();
    }
    assert_eq!(c.peek(b"cheap").unwrap().access_count, 4);
    assert_eq!(put(&mut c, "new", "x", 10)[0].key, b("exp"));
}

#[test]
fn initial_frequency_zero_vs_one() {
    let mut zero = cache(2, 0);
    let mut one = cache(2, 1);
    put(&mut zero, "a", "x", 100);
    put(&mut one, "a", "x", 100);
    assert_eq!(zero.policy().priority(b"a"), Some(0));
    assert!(one.policy().priority(b"a").unwrap() > 0);
    zero.get(b"a", Instant::now()).unwrap();
    assert_eq!(zero.peek(b"a").unwrap().access_count, 1);
    assert!(zero.policy().priority(b"a").unwrap() > 0);
}

#[test]
fn score_uses_accounted_size_once_and_saturates() {
    let size = entry_size(b"a", b"x");
    assert_eq!(gdsf_priority(0, 1, 66, size), PRIORITY_SCALE);
    assert_eq!(gdsf_priority(u128::MAX, u32::MAX, u64::MAX, 1), u128::MAX);
    assert_eq!(gdsf_priority(u128::MAX - 1, 1, 1, 1), u128::MAX);
    assert_eq!(gdsf_priority(0, 0, u64::MAX, 0), 0);
}

#[test]
fn zero_cost_and_aging() {
    let mut c = cache(2, 1);
    put(&mut c, "zero", "x", 0);
    put(&mut c, "priced", "x", 10);
    assert_eq!(put(&mut c, "new", "x", 20)[0].key, b("zero"));
    assert_eq!(c.policy().inflation_l(), 0);
    assert_eq!(put(&mut c, "later", "x", 30)[0].key, b("priced"));
    let l = c.policy().inflation_l();
    assert_eq!(l, gdsf_priority(0, 1, 10, entry_size(b"priced", b"x")));
    assert_eq!(gdsf_priority(l, 1, 0, entry_size(b"late_zero", b"x")), l);
    let next_l = c.policy().priority(b"new").unwrap();
    assert_eq!(put(&mut c, "late_zero", "x", 0)[0].key, b("new"));
    assert_eq!(c.policy().inflation_l(), next_l);
    assert_eq!(c.policy().priority(b"late_zero"), Some(next_l));
}

#[test]
fn clear_resets_inflation_before_the_next_insert() {
    let mut policy = GdsfPolicy::new();
    let first = entry("priced", 10, 0);
    policy.upsert(&first);
    assert_eq!(policy.evict(), Some(first.key));
    assert!(policy.inflation_l() > 0);

    policy.clear();

    assert_eq!(policy.inflation_l(), 0);
    let fresh = entry("fresh", 10, 1);
    policy.upsert(&fresh);
    assert_eq!(
        policy.priority(b"fresh"),
        Some(gdsf_priority(
            0,
            fresh.access_count,
            fresh.cost.micro_usd,
            fresh.accounted_size_bytes
        )),
    );
}

#[test]
fn initial_frequency_changes_first_victim() {
    let mut zero = cache(2, 0);
    let mut one = cache(2, 1);
    for c in [&mut zero, &mut one] {
        put(c, "exp", "x", 100);
        put(c, "cheap", "x", 1);
    }
    assert_eq!(put(&mut zero, "new", "x", 1000)[0].key, b("exp"));
    assert_eq!(put(&mut one, "new", "x", 1000)[0].key, b("cheap"));
}
