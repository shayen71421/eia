use bytes::Bytes;
use eia::economics::Cost;
use eia::engine::{
    AdaptivePolicy, Cache, CacheConfig, ENTRY_OVERHEAD, EvictionPolicy, GdsfPolicy, LfuPolicy,
    LruPolicy, PolicyKind, PutOptions,
};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

const SEED: u64 = 0x5EED_0030;
const STEPS: usize = 20_000;
const CONFIG: CacheConfig = CacheConfig {
    max_entries: 12,
    max_bytes: 1_200,
};

/// SplitMix64: the same sequence on every platform.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}

struct Expected {
    value: Bytes,
    expires_at: Option<Instant>,
}

/// What must be resident, tracked from the operations sent and the evictions reported.
#[derive(Default)]
struct Model(HashMap<Bytes, Expected>);

impl Model {
    fn expired(&self, key: &Bytes, now: Instant) -> bool {
        self.0
            .get(key)
            .is_some_and(|e| e.expires_at.is_some_and(|at| at <= now))
    }
    fn sweep(&mut self, now: Instant) -> usize {
        let before = self.0.len();
        self.0.retain(|_, e| e.expires_at.is_none_or(|at| at > now));
        before - self.0.len()
    }
    fn bytes(&self) -> usize {
        self.0
            .iter()
            .map(|(key, e)| key.len() + e.value.len() + ENTRY_OVERHEAD)
            .sum()
    }
}

/// Every path the sequence must reach, so a quiet one cannot pass.
const PATHS: [&str; 9] = [
    "replaced",
    "evicted for entries",
    "evicted for bytes",
    "hit",
    "deleted",
    "new expiration",
    "expired on get",
    "expired on put",
    "swept",
];

fn check<P: EvictionPolicy>(cache: &Cache<P>, model: &Model, step: usize) {
    let sum: usize = cache.entries().map(|e| e.accounted_size_bytes).sum();
    assert_eq!(cache.entry_count(), cache.entries().count(), "step {step}");
    assert_eq!(cache.entry_count(), model.0.len(), "step {step}");
    assert_eq!(cache.bytes_used(), sum, "step {step}");
    assert_eq!(cache.bytes_used(), model.bytes(), "step {step}");
    assert!(cache.entry_count() <= CONFIG.max_entries, "step {step}");
    assert!(cache.bytes_used() <= CONFIG.max_bytes, "step {step}");
}

fn run<P: EvictionPolicy>(policy: P) {
    let mut cache = Cache::new(CONFIG, policy);
    let mut model = Model::default();
    let mut seen = BTreeMap::new();
    let mut saw = |path: &'static str, n: usize| *seen.entry(path).or_insert(0) += n;
    let mut rng = Rng(SEED);
    // The clock is passed in and only moves here, so nothing sleeps.
    let mut now = Instant::now();

    for step in 0..STEPS {
        now += Duration::from_millis(rng.below(4));
        if step % 100 == 0 {
            // Re-indexes the entries under the adaptive policy; the others ignore it.
            let kinds = [PolicyKind::Lfu, PolicyKind::Gdsf, PolicyKind::Lru];
            cache.switch_adaptive(kinds[step / 100 % 3]);
        }
        let key = Bytes::from(format!("k{}", rng.below(24)));
        match rng.below(20) {
            0..=9 => {
                let value = Bytes::from(vec![b'v'; rng.below(70) as usize]);
                let ttl = (rng.below(3) == 0).then(|| Duration::from_millis(1 + rng.below(60)));
                let expires_at = ttl.map(|ttl| now + ttl);
                let options = PutOptions {
                    cost: Cost {
                        micro_usd: rng.below(1_000),
                    },
                    expires_at,
                    ..Default::default()
                };
                saw("expired on put", model.sweep(now));
                saw("replaced", usize::from(model.0.remove(&key).is_some()));
                let size = key.len() + value.len() + ENTRY_OVERHEAD;
                let evicted = cache
                    .put_at(key.clone(), value.clone(), options, now)
                    .unwrap();
                for entry in evicted {
                    let full = model.0.len() == CONFIG.max_entries;
                    assert!(
                        full || model.bytes() + size > CONFIG.max_bytes,
                        "needless eviction, step {step}"
                    );
                    saw(
                        if full {
                            "evicted for entries"
                        } else {
                            "evicted for bytes"
                        },
                        1,
                    );
                    assert!(model.0.remove(&entry.key).is_some(), "step {step}");
                }
                model.0.insert(key, Expected { value, expires_at });
            }
            10..=14 => {
                if model.expired(&key, now) {
                    model.0.remove(&key);
                    saw("expired on get", 1);
                }
                let expected = model.0.get(&key).map(|e| e.value.clone());
                saw("hit", usize::from(expected.is_some()));
                assert_eq!(cache.get(&key, now).unwrap(), expected, "step {step}");
            }
            15..=17 => {
                let live = !model.expired(&key, now);
                let resident = model.0.remove(&key).is_some();
                saw("deleted", usize::from(live && resident));
                assert_eq!(
                    cache.delete(&key, now).is_some(),
                    live && resident,
                    "step {step}"
                );
            }
            18 => {
                let live = model.0.contains_key(&key) && !model.expired(&key, now);
                let expires_at = now + Duration::from_millis(1 + rng.below(60));
                assert_eq!(
                    cache.set_expiration(&key, now, expires_at),
                    live,
                    "step {step}"
                );
                if live {
                    saw("new expiration", 1);
                    model.0.get_mut(&key).unwrap().expires_at = Some(expires_at);
                } else {
                    model.0.remove(&key);
                }
            }
            _ => {
                let swept = model.sweep(now);
                saw("swept", swept);
                assert_eq!(cache.sweep_expired(now), swept, "step {step}");
            }
        }
        check(&cache, &model, step);
    }

    for path in PATHS {
        assert!(
            seen.get(path).is_some_and(|&n| n > 0),
            "never {path}: {seen:?}"
        );
    }
}

#[test]
fn mixed_operations_keep_lru_accounting_exact() {
    run(LruPolicy::new());
}

#[test]
fn mixed_operations_keep_lfu_accounting_exact() {
    run(LfuPolicy::new());
}

#[test]
fn mixed_operations_keep_gdsf_accounting_exact() {
    run(GdsfPolicy::new());
}

#[test]
fn mixed_operations_keep_adaptive_accounting_exact() {
    run(AdaptivePolicy::new());
}
