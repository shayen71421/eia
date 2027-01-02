## What changed

<!-- Link the issue and describe the focused change. -->

## Verification

- [ ] <code>cargo fmt --check</code>
- [ ] <code>cargo clippy --all-targets -- -D warnings</code>
- [ ] <code>cargo test</code>
- [ ] For server/CLI changes: <code>cargo build --release</code>
- [ ] For Python benchmark changes: <code>python3 -m unittest discover -s scripts/bench -p "test_*.py"</code> and Python compile check

## Scope and evidence

- [ ] <code>SPEC.md</code> and [core invariants](../CONTRIBUTING.md#invariants) are preserved.
- [ ] Relevant tests and docs cover observable changes.
- [ ] If performance-sensitive: raw samples, interleaved order, hardware/tool versions, drift/variance, and negative results are recorded in <code>docs/BENCHMARKS.md</code>.
- [ ] No unmeasured benchmark or savings claim is introduced.

AI assistance (optional): <!-- What it helped with and what you verified yourself. -->
