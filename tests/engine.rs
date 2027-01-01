use bytes::Bytes;
use eia::engine::{
    AdmissionError, Cache, CacheConfig, ENTRY_OVERHEAD, LruPolicy, PutOptions, entry_size,
};
use std::time::{Duration, Instant};

fn b(s: &str) -> Bytes {
    Bytes::copy_from_slice(s.as_bytes())
}
fn cache(entries: usize, bytes: usize) -> Cache<LruPolicy> {
    Cache::new(
        CacheConfig {
            max_entries: entries,
            max_bytes: bytes,
        },
        LruPolicy::new(),
    )
}
fn put(c: &mut Cache<LruPolicy>, k: &str, v: &str) -> Vec<eia::engine::Entry> {
    c.put(b(k), b(v), PutOptions::default()).unwrap()
}

#[test]
fn insert_lookup_replace_delete_and_exact_accounting() {
    let now = Instant::now();
    let mut c = cache(2, 1000);
    assert_eq!(entry_size(b"a", b"xy"), ENTRY_OVERHEAD + 3);
    assert!(put(&mut c, "a", "xy").is_empty());
    assert_eq!(c.entry_count(), 1);
    assert_eq!(c.bytes_used(), 67);
    assert_eq!(c.get(b"a", now).unwrap(), Some(b("xy")));
    assert_eq!(c.peek(b"a").unwrap().access_count, 2);
    put(&mut c, "a", "long");
    assert_eq!(c.bytes_used(), 69);
    assert_eq!(c.peek(b"a").unwrap().access_count, 1);
    assert!(c.exists(b"a", now));
    assert_eq!(c.delete(b"a", now).unwrap().value, b("long"));
    assert_eq!((c.entry_count(), c.bytes_used()), (0, 0));
    assert!(c.delete(b"a", now).is_none());
}

#[test]
fn lru_order_and_entry_limit() {
    let now = Instant::now();
    let mut c = cache(2, 1000);
    put(&mut c, "a", "1");
    put(&mut c, "b", "2");
    assert_eq!(c.get(b"a", now).unwrap(), Some(b("1")));
    let evicted = put(&mut c, "c", "3");
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].key, b("b"));
    assert_eq!(c.evictions(), 1);
    assert_eq!(c.entry_count(), 2);
    assert_eq!(c.bytes_used(), 132);
}

#[test]
fn byte_limit_and_oversized_rejection_preserves_existing() {
    let now = Instant::now();
    let mut c = cache(10, 132);
    put(&mut c, "a", "1");
    put(&mut c, "b", "2");
    let seq = c.peek(b"a").unwrap().seq_id;
    assert_eq!(
        c.put(b("a"), Bytes::from(vec![0; 100]), PutOptions::default())
            .unwrap_err(),
        AdmissionError::Oversized
    );
    assert_eq!(c.peek(b"a").unwrap().seq_id, seq);
    assert_eq!(c.peek(b"a").unwrap().value, b("1"));
    assert_eq!(c.bytes_used(), 132);
    assert_eq!(c.get(b"a", now).unwrap(), Some(b("1")));
    let evicted = put(&mut c, "c", "3");
    assert_eq!(evicted[0].key, b("b"));
    assert_eq!(c.bytes_used(), 132);
}

#[test]
fn entry_at_byte_limit_fits_and_one_extra_byte_leaves_it_unchanged() {
    let max_bytes = ENTRY_OVERHEAD + b"key".len() + b"value".len();
    let mut c = cache(1, max_bytes);

    assert!(put(&mut c, "key", "value").is_empty());
    let seq = c.peek(b"key").unwrap().seq_id;
    assert_eq!(c.peek(b"key").unwrap().value, b("value"));
    assert_eq!(
        (c.entry_count(), c.bytes_used(), c.evictions()),
        (1, max_bytes, 0)
    );

    assert_eq!(
        c.put(b("key"), b("value!"), PutOptions::default())
            .unwrap_err(),
        AdmissionError::Oversized
    );
    assert_eq!(c.peek(b"key").unwrap().value, b("value"));
    assert_eq!(c.peek(b"key").unwrap().seq_id, seq);
    assert_eq!(
        (c.entry_count(), c.bytes_used(), c.evictions()),
        (1, max_bytes, 0)
    );
}

#[test]
fn zero_entry_capacity_rejects_without_mutation() {
    let mut c = cache(0, 1000);
    assert_eq!(
        c.put(b("a"), b("1"), PutOptions::default()).unwrap_err(),
        AdmissionError::NoEntryCapacity
    );
    assert_eq!(c.bytes_used(), 0);
}

#[test]
fn expiration_and_flush_keep_indexes_and_counters_consistent() {
    let now = Instant::now();
    let mut c = cache(2, 1000);
    c.put_at(
        b("a"),
        b("1"),
        PutOptions {
            expires_at: Some(now + Duration::from_millis(1)),
            ..Default::default()
        },
        now,
    )
    .unwrap();
    c.put_at(b("b"), b("2"), PutOptions::default(), now)
        .unwrap();
    assert!(!c.exists(b"a", now + Duration::from_millis(2)));
    assert_eq!(c.expirations(), 1);
    assert_eq!(c.bytes_used(), 66);
    put(&mut c, "c", "3");
    c.flush_db();
    assert_eq!((c.entry_count(), c.bytes_used()), (0, 0));
    put(&mut c, "d", "4");
    assert_eq!(c.get(b"d", now).unwrap(), Some(b("4")));
    assert_eq!(c.expirations(), 1);
}

#[test]
fn sweep_expired_removes_only_expired_entries() {
    let now = Instant::now();
    let mut c = cache(3, 1000);
    c.put_at(
        b("a"),
        b("1"),
        PutOptions {
            expires_at: Some(now + Duration::from_secs(1)),
            ..Default::default()
        },
        now,
    )
    .unwrap();
    c.put_at(b("b"), b("2"), PutOptions::default(), now)
        .unwrap();
    assert_eq!(c.sweep_expired(now + Duration::from_secs(2)), 1);
    assert_eq!(
        (c.entry_count(), c.bytes_used(), c.expirations()),
        (1, 66, 1)
    );
}
