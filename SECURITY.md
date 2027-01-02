# Security policy

EIA v0.2.0 is an in-memory RESP2 subset. It has **no built-in authentication or TLS**. Do not expose its RESP2 or metrics listener to untrusted networks. Bind to loopback for local development; use network isolation and a trusted TLS/authenticating boundary if evaluating it outside a local machine. The logical byte cap is not a process RSS cap.

For a potential vulnerability, avoid posting exploit details or credentials in a public issue. Use the repository's [Security page](https://github.com/shayen71421/eia/security) and private vulnerability-reporting option if enabled, or contact the [repository owner](https://github.com/shayen71421) privately through a contact method they provide. Include the affected version/commit, a minimal reproduction, and likely impact. No private reporting channel is guaranteed by this document; if one is unavailable, request a safe contact route without publishing sensitive details.

General bugs and feature ideas belong in [Issues](https://github.com/shayen71421/eia/issues). See [CONTRIBUTING.md](CONTRIBUTING.md) and the [roadmap](docs/ROADMAP.md) for scope.
