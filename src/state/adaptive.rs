use super::PendingReads;
use crate::engine::{CacheConfig, Entry, EvictionPolicy, PolicyKind, entry_size};
use bytes::Bytes;
use std::collections::HashMap;
use std::time::Instant;

const METADATA_OVERHEAD: usize = 88;

#[derive(Clone)]
struct MetaEntry {
    key: Bytes,
    size: usize,
    cost: u64,
    expires_at: Option<Instant>,
    freq: u32,
    seq: u128,
}

struct Candidate {
    config: CacheConfig,
    entries: HashMap<Bytes, MetaEntry>,
    bytes: usize,
    seq: u128,
    policy: Box<dyn EvictionPolicy + Send>,
    expiring: usize,
}

impl Candidate {
    fn new(config: CacheConfig, kind: PolicyKind) -> Self {
        Self {
            config,
            entries: HashMap::new(),
            bytes: 0,
            seq: 0,
            policy: kind.new_policy(),
            expiring: 0,
        }
    }
    fn synthetic(entry: &MetaEntry) -> Entry {
        Entry {
            key: entry.key.clone(),
            value: Bytes::new(),
            accounted_size_bytes: entry.size,
            cost: crate::economics::Cost {
                micro_usd: entry.cost,
            },
            class: None,
            supplied_ms: None,
            observed_fill_ms: None,
            expires_at: entry.expires_at,
            access_count: entry.freq,
            seq_id: entry.seq,
        }
    }
    fn remove(&mut self, key: &[u8]) {
        if let Some(entry) = self.entries.remove(key) {
            self.policy.remove(key);
            self.bytes -= entry.size;
            self.expiring -= usize::from(entry.expires_at.is_some());
        }
    }
    fn sweep(&mut self, now: Instant) {
        if self.expiring == 0 {
            return;
        }
        let expired: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| e.expires_at.is_some_and(|at| now >= at))
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            self.remove(&key);
        }
    }
    fn expire_key(&mut self, key: &[u8], now: Instant) {
        if self
            .entries
            .get(key)
            .is_some_and(|e| e.expires_at.is_some_and(|at| now >= at))
        {
            self.remove(key);
        }
    }
    fn access(&mut self, key: &[u8], now: Instant) -> bool {
        // No candidate entry can expire when none carries a TTL.
        if self.expiring != 0 {
            self.expire_key(key, now);
        }
        if let Some(entry) = self.entries.get_mut(key) {
            self.seq = self.seq.saturating_add(1);
            entry.seq = self.seq;
            entry.freq = entry.freq.saturating_add(1);
            self.policy.upsert(&Self::synthetic(entry));
            true
        } else {
            false
        }
    }
    fn insert(
        &mut self,
        key: Bytes,
        size: usize,
        cost: u64,
        expires_at: Option<Instant>,
        now: Instant,
    ) {
        if self.config.max_entries == 0
            || size > self.config.max_bytes
            || expires_at.is_some_and(|at| at <= now)
        {
            return;
        }
        self.sweep(now);
        self.remove(&key);
        while self.entries.len() >= self.config.max_entries
            || self.bytes > self.config.max_bytes - size
        {
            if let Some(victim) = self.policy.evict() {
                self.remove(&victim);
            } else {
                break;
            }
        }
        self.seq = self.seq.saturating_add(1);
        let entry = MetaEntry {
            key: key.clone(),
            size,
            cost,
            expires_at,
            freq: 1,
            seq: self.seq,
        };
        self.expiring += usize::from(expires_at.is_some());
        self.policy.upsert(&Self::synthetic(&entry));
        self.bytes += size;
        self.entries.insert(key, entry);
    }
    fn set_expiration(&mut self, key: &[u8], deadline: Instant) {
        if let Some(entry) = self.entries.get_mut(key)
            && entry.expires_at.replace(deadline).is_none()
        {
            self.expiring += 1;
        }
    }
    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.policy.clear();
        self.expiring = 0;
    }
    fn metadata_bytes(&self) -> usize {
        self.entries
            .values()
            .map(|e| METADATA_OVERHEAD.saturating_add(e.key.len()))
            .sum()
    }
}

/// Shadow candidates record known recomputation costs only. They never own value bytes.
pub struct AdaptiveController {
    candidates: [Candidate; 3],
    pending: PendingReads<[bool; 3]>,
    window_costs: [u128; 3],
    production_window_cost: u128,
    last_production_window_cost: u128,
    last_window_costs: [u128; 3],
    window_ops: u64,
    total_ops: u64,
    last_switch_op: u64,
    window: u64,
    cooldown: u64,
    min_gain_bps: u16,
    switches: u64,
    last_reason: String,
    last_reason_code: &'static str,
}

impl AdaptiveController {
    pub fn new(config: CacheConfig, window: u64, cooldown: u64, min_gain_bps: u16) -> Self {
        Self {
            candidates: PolicyKind::ALL.map(|kind| Candidate::new(config, kind)),
            pending: PendingReads::new(config.max_entries),
            window_costs: [0; 3],
            production_window_cost: 0,
            last_production_window_cost: 0,
            last_window_costs: [0; 3],
            window_ops: 0,
            total_ops: 0,
            last_switch_op: 0,
            window: window.max(1),
            cooldown,
            min_gain_bps: min_gain_bps.min(10_000),
            switches: 0,
            last_reason: "initial LRU".into(),
            last_reason_code: "initial_lru",
        }
    }
    pub fn record_read(
        &mut self,
        key: Bytes,
        production_cost: Option<u64>,
        now: Instant,
        expires_at: Instant,
    ) {
        self.record_observation(key, production_cost, now, expires_at, false);
    }
    pub(super) fn record_observation(
        &mut self,
        key: Bytes,
        production_cost: Option<u64>,
        now: Instant,
        expires_at: Instant,
        leased: bool,
    ) {
        let hits = std::array::from_fn(|index| self.candidates[index].access(&key, now));
        self.window_ops = self.window_ops.saturating_add(1);
        self.total_ops = self.total_ops.saturating_add(1);
        if let Some(cost) = production_cost {
            for (index, hit) in hits.into_iter().enumerate() {
                if !hit {
                    self.window_costs[index] =
                        self.window_costs[index].saturating_add(cost as u128);
                }
            }
        } else {
            self.pending.insert(key, hits, now, expires_at, leased);
        }
    }

    /// After observing a production hit, load only the candidates that missed.
    /// The caller already refreshed resident entries in record_read.
    pub(super) fn fill_missing(&mut self, entry: &Entry, now: Instant) {
        for candidate in &mut self.candidates {
            if !candidate.entries.contains_key(&entry.key) {
                candidate.insert(
                    entry.key.clone(),
                    entry.accounted_size_bytes,
                    entry.cost.micro_usd,
                    entry.expires_at,
                    now,
                );
            }
        }
    }

    fn resolve_fill(&mut self, key: &[u8], cost: u64, now: Instant) -> [bool; 3] {
        if let Some(pending) = self.pending.remove(key).filter(|p| now < p.expires_at) {
            self.production_window_cost = self.production_window_cost.saturating_add(cost as u128);
            for (index, hit) in pending.hits.into_iter().enumerate() {
                if !hit {
                    self.window_costs[index] =
                        self.window_costs[index].saturating_add(cost as u128);
                }
            }
            pending.hits
        } else {
            // A direct overwrite with no live observation updates every copy.
            [false; 3]
        }
    }
    pub fn charge_fill(&mut self, key: &[u8], cost: u64, now: Instant) {
        self.resolve_fill(key, cost, now);
    }
    pub fn apply_write(
        &mut self,
        key: Bytes,
        value: &[u8],
        cost: u64,
        expires_at: Option<Instant>,
        now: Instant,
    ) {
        let hits = self.resolve_fill(&key, cost, now);
        let size = entry_size(&key, value);
        for (candidate, hit) in self.candidates.iter_mut().zip(hits) {
            if !hit {
                candidate.insert(key.clone(), size, cost, expires_at, now);
            }
        }
    }
    pub fn insert(
        &mut self,
        key: Bytes,
        value: &[u8],
        cost: u64,
        expires_at: Option<Instant>,
        now: Instant,
    ) {
        let size = entry_size(&key, value);
        for candidate in &mut self.candidates {
            candidate.insert(key.clone(), size, cost, expires_at, now);
        }
    }
    pub fn evaluate(&mut self, current: PolicyKind) -> Option<PolicyKind> {
        if self.window_ops < self.window {
            return None;
        }
        // A run of unfilled misses can take the window past the threshold.
        let reads = self.window_ops;
        self.last_window_costs = self.window_costs;
        self.last_production_window_cost = self.production_window_cost;
        self.window_costs = [0; 3];
        self.production_window_cost = 0;
        self.window_ops = 0;
        if self.total_ops.saturating_sub(self.last_switch_op) < self.cooldown {
            return None;
        }
        // A shadow that has run since startup can diverge from the active index after
        // a policy switch. Compare alternatives with the active production cost.
        let current_cost = self.last_production_window_cost;
        if current_cost == 0 {
            return None;
        }
        let best = PolicyKind::ALL
            .into_iter()
            .filter(|kind| *kind != current)
            .min_by_key(|kind| (self.last_window_costs[kind.index()], kind.index()))
            .unwrap();
        let best_cost = self.last_window_costs[best.index()];
        if best == current || best_cost >= current_cost {
            return None;
        }
        let gain = current_cost - best_cost;
        if gain.saturating_mul(10_000) < current_cost.saturating_mul(self.min_gain_bps as u128) {
            return None;
        }
        self.switches = self.switches.saturating_add(1);
        self.last_switch_op = self.total_ops;
        self.last_reason = format!(
            "{} estimated {} micro-USD vs {} at {} micro-USD over {} reads",
            best.name(),
            best_cost,
            current.name(),
            current_cost,
            reads
        );
        self.last_reason_code = match (current, best) {
            (PolicyKind::Lru, PolicyKind::Lfu) => "lfu_over_lru",
            (PolicyKind::Lru, PolicyKind::Gdsf) => "gdsf_f1_over_lru",
            (PolicyKind::Lfu, PolicyKind::Lru) => "lru_over_lfu",
            (PolicyKind::Lfu, PolicyKind::Gdsf) => "gdsf_f1_over_lfu",
            (PolicyKind::Gdsf, PolicyKind::Lru) => "lru_over_gdsf_f1",
            (PolicyKind::Gdsf, PolicyKind::Lfu) => "lfu_over_gdsf_f1",
            _ => "initial_lru",
        };
        Some(best)
    }
    pub fn remove(&mut self, key: &[u8]) {
        for c in &mut self.candidates {
            c.remove(key);
        }
        self.pending.remove(key);
    }
    pub fn set_expiration(&mut self, key: &[u8], deadline: Instant) {
        self.set_expiration_at(key, deadline, Instant::now());
    }
    pub(super) fn set_expiration_at(&mut self, key: &[u8], deadline: Instant, now: Instant) {
        for c in &mut self.candidates {
            c.expire_key(key, now);
            c.set_expiration(key, deadline);
        }
    }
    pub fn sweep(&mut self, now: Instant) {
        for c in &mut self.candidates {
            c.sweep(now);
        }
        self.pending.sweep(now);
    }
    pub fn clear(&mut self) {
        for c in &mut self.candidates {
            c.clear();
        }
        self.pending.clear();
        self.window_costs = [0; 3];
        self.production_window_cost = 0;
        self.window_ops = 0;
    }
    pub fn metadata_bytes(&self) -> usize {
        self.candidates
            .iter()
            .map(Candidate::metadata_bytes)
            .sum::<usize>()
            + self.pending.len() * 64
    }
    pub fn switches(&self) -> u64 {
        self.switches
    }
    pub fn last_reason(&self) -> &str {
        &self.last_reason
    }
    pub fn last_reason_code(&self) -> &'static str {
        self.last_reason_code
    }
    pub fn window_costs(&self) -> [u128; 3] {
        self.window_costs
    }
    pub fn last_window_costs(&self) -> [u128; 3] {
        self.last_window_costs
    }
    pub fn window_ops(&self) -> u64 {
        self.window_ops
    }
    pub fn production_window_cost(&self) -> u128 {
        self.production_window_cost
    }
    pub fn last_production_window_cost(&self) -> u128 {
        self.last_production_window_cost
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn clear_pending(&mut self, key: &[u8]) {
        self.pending.remove(key);
    }
    pub fn reset_counters(&mut self) {
        self.switches = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn candidate_access_without_ttls_preserves_victim_order() {
        let now = Instant::now();
        let config = CacheConfig {
            max_entries: 2,
            max_bytes: 130,
        };
        for kind in PolicyKind::ALL {
            let mut candidate = Candidate::new(config, kind);
            candidate.insert(Bytes::from_static(b"a"), 65, 42, None, now);
            candidate.insert(Bytes::from_static(b"b"), 65, 42, None, now);
            assert_eq!(candidate.expiring, 0);
            assert!(candidate.access(b"a", now));
            assert_eq!(candidate.policy.evict(), Some(Bytes::from_static(b"b")));
        }
    }

    #[test]
    fn candidate_access_still_removes_expired_ttl_entry() {
        let now = Instant::now();
        let deadline = now + Duration::from_millis(10);
        let mut candidate = Candidate::new(
            CacheConfig {
                max_entries: 1,
                max_bytes: 65,
            },
            PolicyKind::Lru,
        );
        candidate.insert(Bytes::from_static(b"a"), 65, 42, Some(deadline), now);
        assert_eq!(candidate.expiring, 1);
        assert!(candidate.access(b"a", now + Duration::from_millis(5)));
        assert!(!candidate.access(b"a", deadline));
        assert_eq!(candidate.expiring, 0);
        assert_eq!(candidate.bytes, 0);
        assert!(candidate.entries.is_empty());
    }
}
