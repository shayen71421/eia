use bytes::{Buf, Bytes, BytesMut};
use eia::economics::CostInput;
use eia::engine::CacheConfig;
use eia::engine::{EvictionPolicy, GdsfPolicy};
use eia::lease::LeaseCoordinator;
use eia::protocol::{Frame, encode, parse_frame};
use eia::server::{DynState, run};
use eia::state::{ServerState, StateConfig};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::{Duration, timeout};

struct TestServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
    state: DynState,
}
impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn start(entries: usize, bytes: usize) -> TestServer {
    let cfg = StateConfig {
        cache: CacheConfig {
            max_entries: entries,
            max_bytes: bytes,
        },
        default_lease_timeout_ms: 500,
        wait_retry_ms: 17,
        ..Default::default()
    };
    start_with_config(cfg).await
}
async fn start_with_config(cfg: StateConfig) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let policy: Box<dyn EvictionPolicy + Send> = Box::new(GdsfPolicy::new());
    let state: DynState = Arc::new(Mutex::new(ServerState::new(
        cfg,
        policy,
        LeaseCoordinator::with_seed(1_000_000),
    )));
    let task_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        run(listener, task_state, "GDSF".into()).await.unwrap();
    });
    TestServer { addr, task, state }
}
struct Client {
    stream: TcpStream,
    buffer: BytesMut,
}
impl Client {
    async fn connect(addr: SocketAddr) -> Self {
        Self {
            stream: TcpStream::connect(addr).await.unwrap(),
            buffer: BytesMut::new(),
        }
    }
    async fn write(&mut self, frame: Frame) {
        self.stream.write_all(&encode(&frame)).await.unwrap();
    }
    async fn raw(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).await.unwrap();
    }
    async fn read(&mut self) -> Frame {
        timeout(Duration::from_secs(2), async {
            loop {
                if let Some((frame, used)) = parse_frame(&self.buffer).unwrap() {
                    self.buffer.advance(used);
                    return frame;
                }
                assert!(
                    self.stream.read_buf(&mut self.buffer).await.unwrap() > 0,
                    "unexpected EOF"
                );
            }
        })
        .await
        .expect("response timeout")
    }
    async fn call(&mut self, args: &[&str]) -> Frame {
        self.write(command(args)).await;
        self.read().await
    }
}
fn command(args: &[&str]) -> Frame {
    Frame::Array(args.iter().map(|x| Frame::bulk((*x).to_owned())).collect())
}
fn b(s: &str) -> Frame {
    Frame::bulk(s.to_owned())
}
fn integer(frame: Frame) -> i128 {
    if let Frame::Integer(n) = frame {
        n
    } else {
        panic!("expected integer: {frame:?}")
    }
}
fn token(frame: Frame) -> i128 {
    if let Frame::Array(items) = frame {
        assert_eq!(items[0], b("LEASE"));
        integer(items[1].clone())
    } else {
        panic!("expected array")
    }
}
fn json(frame: Frame) -> Value {
    if let Frame::Bulk(Some(data)) = frame {
        serde_json::from_slice(&data).unwrap()
    } else {
        panic!("expected JSON bulk: {frame:?}")
    }
}
fn error(frame: Frame) {
    assert!(
        matches!(frame, Frame::Error(ref s) if s.starts_with("ERR")),
        "{frame:?}"
    );
}

#[tokio::test]
async fn standard_commands_and_ttl() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    assert_eq!(c.call(&["pInG"]).await, Frame::simple("PONG"));
    assert_eq!(c.call(&["SELECT", "0"]).await, Frame::simple("OK"));
    assert_eq!(c.call(&["PING", "hello"]).await, b("hello"));
    assert_eq!(c.call(&["GET", "missing"]).await, Frame::Bulk(None));
    assert_eq!(
        c.call(&["SET", "a", "v", "EX", "5"]).await,
        Frame::simple("OK")
    );
    assert_eq!(c.call(&["GET", "a"]).await, b("v"));
    error(c.call(&["SELECT", "1"]).await);
    error(c.call(&["SELECT", "not-a-number"]).await);
    assert_eq!(c.call(&["GET", "a"]).await, b("v"));
    assert_eq!(
        c.call(&["EXISTS", "a", "a", "missing"]).await,
        Frame::Integer(2)
    );
    assert!((0..=5).contains(&integer(c.call(&["TTL", "a"]).await)));
    assert_eq!(c.call(&["EXPIRE", "a", "20"]).await, Frame::Integer(1));
    assert_eq!(c.call(&["DEL", "a", "missing"]).await, Frame::Integer(1));
    assert_eq!(c.call(&["TTL", "a"]).await, Frame::Integer(-2));
    assert_eq!(
        c.call(&["SET", "b", "v", "PX", "5000"]).await,
        Frame::simple("OK")
    );
    assert_eq!(c.call(&["EXPIRE", "b", "0"]).await, Frame::Integer(1));
    assert_eq!(c.call(&["GET", "b"]).await, Frame::Bulk(None));
    let info = c.call(&["INFO"]).await;
    assert!(
        matches!(info,Frame::Bulk(Some(ref data)) if String::from_utf8_lossy(data).contains("EIA"))
    );
    assert_eq!(c.call(&["FLUSHDB"]).await, Frame::simple("OK"));
    assert_eq!(c.call(&["EXISTS", "a", "b"]).await, Frame::Integer(0));
}

#[test]
fn state_ttl_keeps_subsecond_duration_until_exact_expiry() {
    let mut state = ServerState::new(
        StateConfig::default(),
        GdsfPolicy::new(),
        LeaseCoordinator::with_seed(0),
    );
    let now = Instant::now();
    let ttl = Duration::from_millis(950);
    let deadline = now + ttl;
    state
        .set(
            Bytes::from_static(b"short"),
            Bytes::from_static(b"value"),
            CostInput::default(),
            Some(ttl),
            now,
        )
        .unwrap();

    assert_eq!(state.ttl(b"short", now), Some(Some(ttl)));
    let remaining = Duration::from_millis(1);
    assert_eq!(
        state.ttl(b"short", deadline - remaining),
        Some(Some(remaining))
    );
    assert_eq!(state.ttl(b"short", deadline), None);
    assert!(!state.exists(b"short", deadline));
}

#[tokio::test]
async fn subsecond_px_ttl_rounds_down_to_zero_then_reports_missing() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    // Send SET and TTL together to give the live TTL check the whole PX
    // interval, without waiting for a round trip between the two commands.
    let mut pipeline = encode(&command(&["SET", "short", "value", "PX", "950"]));
    pipeline.extend(encode(&command(&["TTL", "short"])));
    c.raw(&pipeline).await;
    assert_eq!(c.read().await, Frame::simple("OK"));
    assert_eq!(c.read().await, Frame::Integer(0));

    timeout(Duration::from_secs(5), async {
        loop {
            let ttl = c.call(&["TTL", "short"]).await;
            if ttl == Frame::Integer(-2) {
                break;
            }
            assert_eq!(ttl, Frame::Integer(0));
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("short-lived key did not expire");
    assert_eq!(c.call(&["GET", "short"]).await, Frame::Bulk(None));
}

#[tokio::test]
async fn quit_replies_and_closes_only_its_connection() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    c.raw(&encode(&command(&["QUIT"]))).await;
    assert_eq!(c.read().await, Frame::simple("OK"));
    let mut tail = [0; 1];
    assert_eq!(c.stream.read(&mut tail).await.unwrap(), 0);
    let mut other = Client::connect(server.addr).await;
    assert_eq!(other.call(&["PING"]).await, Frame::simple("PONG"));
}

#[tokio::test]
async fn write_options_cost_classes_and_stats_suite() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    assert_eq!(
        c.call(&["COST.CLASS.SET", "sql:lookup", "42"]).await,
        Frame::simple("OK")
    );
    assert_eq!(
        json(c.call(&["COST.CLASS.GET", "sql:lookup"]).await)["micro_usd"],
        42
    );
    assert_eq!(
        c.call(&["COST.CLASS.GET", "absent"]).await,
        Frame::Bulk(None)
    );
    assert_eq!(
        json(c.call(&["COST.CLASS.LIST"]).await)
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        c.call(&["SET", "a", "v", "CLASS", "sql:lookup"]).await,
        Frame::simple("OK")
    );
    assert_eq!(
        c.call(&["COST.CLASS.SET", "sql:lookup", "99"]).await,
        Frame::simple("OK")
    );
    let classes = json(c.call(&["COST.STATS", "CLASSES"]).await);
    assert_eq!(classes[0]["entries_current"], 1);
    assert_eq!(classes[0]["micro_usd"], 99);
    let top = json(c.call(&["COST.STATS", "TOPKEYS", "1"]).await);
    assert_eq!(top[0]["cost_micro_usd"], 42);
    error(c.call(&["SET", "bad", "v", "CLASS", "unknown"]).await);
    error(c.call(&["SET", "bad", "v", "EX", "0"]).await);
    error(c.call(&["SET", "bad", "v", "PX", "-1"]).await);
    error(c.call(&["SET", "bad", "v", "COST_MS", "abc"]).await);
    assert_eq!(c.call(&["GET", "missing"]).await, Frame::Bulk(None));
    let stats = json(c.call(&["COST.STATS"]).await);
    assert_eq!(stats["production"]["misses"], 1);
    assert_eq!(stats["shadow_lru"]["misses"], 1);
    assert_eq!(stats["memory_bytes"], 66);
    assert_eq!(c.call(&["COST.STATS", "RESET"]).await, Frame::simple("OK"));
    assert_eq!(
        json(c.call(&["COST.STATS"]).await)["production"]["misses"],
        0
    );
    assert_eq!(c.call(&["GET", "a"]).await, b("v"));
    assert_eq!(
        json(c.call(&["COST.CLASS.GET", "sql:lookup"]).await)["micro_usd"],
        99
    );
}

#[tokio::test]
async fn fragmented_pipelined_and_binary_bulk_requests() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    let request = encode(&command(&["SET", "key", "value"]));
    for byte in request {
        c.raw(&[byte]).await;
    }
    assert_eq!(c.read().await, Frame::simple("OK"));
    let mut pipeline = encode(&command(&["GET", "key"]));
    pipeline.extend(encode(&command(&["PING"])));
    pipeline.extend(encode(&command(&["DEL", "key"])));
    c.raw(&pipeline).await;
    assert_eq!(c.read().await, b("value"));
    assert_eq!(c.read().await, Frame::simple("PONG"));
    assert_eq!(c.read().await, Frame::Integer(1));
    let binary = Frame::Array(vec![
        b("SET"),
        b("raw"),
        Frame::Bulk(Some(Bytes::from_static(b"a\0b\r\n"))),
    ]);
    c.write(binary).await;
    assert_eq!(c.read().await, Frame::simple("OK"));
    assert_eq!(
        c.call(&["GET", "raw"]).await,
        Frame::Bulk(Some(Bytes::from_static(b"a\0b\r\n")))
    );
}

#[tokio::test]
async fn pipelined_mixed_replies_keep_order_across_partial_reads() {
    let server = start(10, 1000).await;
    let mut client = Client::connect(server.addr).await;
    let mut first = encode(&command(&["SET", "item", "value"]));
    first.extend(encode(&command(&["GET", "item"])));
    first.extend(encode(&command(&["SET", "bad", "value", "EX", "0"])));
    let ping = encode(&command(&["PING"]));
    let split = ping.len() - 2;
    first.extend_from_slice(&ping[..split]);
    client.raw(&first).await;

    assert_eq!(client.read().await, Frame::simple("OK"));
    assert_eq!(client.read().await, b("value"));
    error(client.read().await);

    let mut rest = ping[split..].to_vec();
    for _ in 0..64 {
        rest.extend(encode(&command(&["PING", "burst"])));
    }
    rest.extend(encode(&command(&["DEL", "item"])));
    rest.extend(encode(&command(&["GET", "item"])));
    rest.extend(encode(&command(&["QUIT"])));
    rest.extend(encode(&command(&["PING", "after-quit"])));
    client.raw(&rest).await;

    assert_eq!(client.read().await, Frame::simple("PONG"));
    for _ in 0..64 {
        assert_eq!(client.read().await, b("burst"));
    }
    assert_eq!(client.read().await, Frame::Integer(1));
    assert_eq!(client.read().await, Frame::Bulk(None));
    assert_eq!(client.read().await, Frame::simple("OK"));
    let mut tail = [0; 1];
    assert_eq!(client.stream.read(&mut tail).await.unwrap(), 0);
}

#[tokio::test]
async fn pipelined_five_thousand_replies_flush_before_quit() {
    let server = start(10, 1000).await;
    let mut client = Client::connect(server.addr).await;
    let mut requests = Vec::new();
    for index in 0..5_000 {
        if index % 100 == 0 {
            requests.extend(encode(&command(&["UNKNOWN_COMMAND"])));
        } else {
            requests.extend(encode(&command(&["PING"])));
        }
    }
    let quit = encode(&command(&["QUIT"]));
    let split = quit.len() - 1;
    requests.extend_from_slice(&quit[..split]);
    client.raw(&requests).await;
    client.raw(&quit[split..]).await;
    for index in 0..5_000 {
        if index % 100 == 0 {
            error(client.read().await);
        } else {
            assert_eq!(client.read().await, Frame::simple("PONG"));
        }
    }
    assert_eq!(client.read().await, Frame::simple("OK"));
    let mut tail = [0; 1];
    assert_eq!(client.stream.read(&mut tail).await.unwrap(), 0);
}

#[tokio::test]
async fn oversized_single_reply_preserves_order_across_batch_flush() {
    let server = start(10, 512 * 1024).await;
    let mut client = Client::connect(server.addr).await;
    let value = Bytes::from(vec![b'x'; 70 * 1024]);
    client
        .write(Frame::Array(vec![
            b("SET"),
            b("large"),
            Frame::bulk(value.clone()),
        ]))
        .await;
    assert_eq!(client.read().await, Frame::simple("OK"));
    let mut requests = encode(&command(&["PING"]));
    requests.extend(encode(&command(&["GET", "large"])));
    requests.extend(encode(&command(&["PING", "after"])));
    requests.extend(encode(&command(&["QUIT"])));
    client.raw(&requests).await;
    assert_eq!(client.read().await, Frame::simple("PONG"));
    assert_eq!(client.read().await, Frame::Bulk(Some(value)));
    assert_eq!(client.read().await, b("after"));
    assert_eq!(client.read().await, Frame::simple("OK"));
    let mut tail = [0; 1];
    assert_eq!(client.stream.read(&mut tail).await.unwrap(), 0);
}

#[tokio::test]
async fn malformed_and_oversized_frames_return_error_and_close() {
    let server = start(10, 1000).await;
    for raw in [
        b"$-2\r\n".as_slice(),
        b"*99999999\r\n",
        b"$999999999\r\n",
        b"?bad\r\n",
        b"*1\n",
        b"$3\r\nabcxx",
    ] {
        let mut c = Client::connect(server.addr).await;
        c.raw(raw).await;
        error(c.read().await);
        let mut tail = [0; 1];
        assert_eq!(
            timeout(Duration::from_secs(2), c.stream.read(&mut tail))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    }
    let mut c = Client::connect(server.addr).await;
    c.raw(b"*2\r\n$4\r\nPING\r\n$5\r\nhe").await;
    c.stream.shutdown().await.unwrap();
    let mut tail = [0; 1];
    assert_eq!(
        timeout(Duration::from_secs(2), c.stream.read(&mut tail))
            .await
            .unwrap()
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn lease_commands_status_wait_release_and_commit_validation() {
    let server = start(2, 140).await;
    let mut c = Client::connect(server.addr).await;
    let t = token(c.call(&["CACHE.LEASE.ACQUIRE", "k"]).await);
    assert_eq!(
        c.call(&["CACHE.LEASE.ACQUIRE", "k"]).await,
        Frame::Array(vec![b("WAIT"), Frame::Integer(17)])
    );
    let status = c.call(&["CACHE.LEASE.STATUS", "k"]).await;
    assert!(
        matches!(status,Frame::Array(ref v) if v.len()==3 && v[0]==b("ACTIVE") && v[2]==Frame::Integer(1))
    );
    assert!(!format!("{status:?}").contains(&t.to_string()));
    error(
        c.call(&["CACHE.LEASE.COMMIT", "k", &(t + 1).to_string(), "v"])
            .await,
    );
    error(
        c.call(&["CACHE.LEASE.COMMIT", "k", &t.to_string(), &"x".repeat(100)])
            .await,
    );
    error(
        c.call(&[
            "CACHE.LEASE.COMMIT",
            "k",
            &t.to_string(),
            "v",
            "CLASS",
            "missing",
        ])
        .await,
    );
    assert!(
        matches!(c.call(&["CACHE.LEASE.STATUS","k"]).await,Frame::Array(ref v) if v[0]==b("ACTIVE"))
    );
    assert_eq!(
        c.call(&[
            "CACHE.LEASE.COMMIT",
            "k",
            &t.to_string(),
            "v",
            "COST_MICROUSD",
            "7"
        ])
        .await,
        Frame::simple("OK")
    );
    assert_eq!(
        c.call(&["CACHE.LEASE.ACQUIRE", "k"]).await,
        Frame::Array(vec![b("HIT"), b("v")])
    );
    assert_eq!(
        json(c.call(&["COST.STATS"]).await)["stampede_avoided_micro_usd"],
        7
    );
    let t = token(c.call(&["CACHE.LEASE.ACQUIRE", "other"]).await);
    error(
        c.call(&["CACHE.LEASE.RELEASE", "other", &(t + 1).to_string()])
            .await,
    );
    assert_eq!(
        c.call(&["CACHE.LEASE.RELEASE", "other", &t.to_string()])
            .await,
        Frame::simple("OK")
    );
    assert_eq!(
        c.call(&["CACHE.LEASE.STATUS", "other"]).await,
        Frame::Array(vec![b("NONE")])
    );
}

async fn stale_commit_after<F: FnOnce(i128) -> Vec<&'static str>>(server: &TestServer, action: F) {
    let mut c = Client::connect(server.addr).await;
    let t = token(c.call(&["CACHE.LEASE.ACQUIRE", "lease"]).await);
    let action_args = action(t);
    assert!(!matches!(c.call(&action_args).await, Frame::Error(_)));
    error(
        c.call(&["CACHE.LEASE.COMMIT", "lease", &t.to_string(), "stale"])
            .await,
    );
}

#[tokio::test]
async fn lease_invalidation_over_sockets() {
    let server = start(3, 1000).await;
    stale_commit_after(&server, |_| vec!["DEL", "lease"]).await;
    stale_commit_after(&server, |_| vec!["EXPIRE", "lease", "0"]).await;
    stale_commit_after(&server, |_| vec!["SET", "lease", "new"]).await;
    let mut c = Client::connect(server.addr).await;
    assert_eq!(c.call(&["GET", "lease"]).await, b("new"));
    c.call(&["DEL", "lease"]).await;
    stale_commit_after(&server, |_| vec!["FLUSHDB"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_socket_acquire_has_single_lease_then_commit() {
    let server = start(5, 1000).await;
    let count = 8;
    let barrier = Arc::new(tokio::sync::Barrier::new(count));
    let mut tasks = Vec::new();
    for _ in 0..count {
        let addr = server.addr;
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            let mut c = Client::connect(addr).await;
            barrier.wait().await;
            c.call(&["CACHE.LEASE.ACQUIRE", "race"]).await
        }));
    }
    let mut lease = 0;
    let mut waits = 0;
    for task in tasks {
        match task.await.unwrap() {
            Frame::Array(v) if v[0] == b("LEASE") => lease = integer(v[1].clone()),
            Frame::Array(v) if v[0] == b("WAIT") => waits += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(lease > 0);
    assert_eq!(waits, count - 1);
    let mut c = Client::connect(server.addr).await;
    assert_eq!(
        c.call(&[
            "CACHE.LEASE.COMMIT",
            "race",
            &lease.to_string(),
            "done",
            "COST_MICROUSD",
            "3"
        ])
        .await,
        Frame::simple("OK")
    );
    assert_eq!(c.call(&["GET", "race"]).await, b("done"));
    let stats = json(c.call(&["COST.STATS"]).await);
    assert_eq!(stats["production"]["misses"], 1);
    assert_eq!(stats["coalesced_waits"], count - 1);
    assert_eq!(stats["stampede_avoided_micro_usd"], 3 * (count - 1));
}

#[test]
fn resp2_frame_roundtrip_and_partial_parser() {
    let frame = Frame::Array(vec![
        Frame::Simple(Bytes::from_static(b"OK")),
        Frame::Integer(-42),
        Frame::Bulk(None),
        Frame::Error("ERR sample".into()),
        Frame::NullArray,
    ]);
    let encoded = encode(&frame);
    assert_eq!(parse_frame(&encoded).unwrap(), Some((frame, encoded.len())));
    for prefix in 0..encoded.len() {
        assert_eq!(parse_frame(&encoded[..prefix]).unwrap(), None);
    }
    assert!(parse_frame(b"+bad\nline\r\n").is_err());
    assert!(parse_frame(b"*-3\r\n").is_err());
}

#[test]
fn parser_accepts_maximum_depth_and_rejects_one_more_level() {
    let valid = format!("{}+ok\r\n", "*1\r\n".repeat(16));
    assert!(parse_frame(valid.as_bytes()).is_ok());
    let too_deep = format!("{}+ok\r\n", "*1\r\n".repeat(17));
    assert_eq!(
        parse_frame(too_deep.as_bytes()),
        Err(eia::protocol::ParseError::TooDeep)
    );
}

#[test]
fn cli_help_describes_the_active_metrics_listener() {
    use clap::{Parser, error::ErrorKind};
    use eia::config::Cli;

    let help = Cli::try_parse_from(["eia", "--help"]).unwrap_err();
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    let help = help.to_string();
    let (_, metrics) = help.split_once("--metrics-port").expect("metrics option");
    let metrics = metrics.split("--max-entries").next().unwrap();
    assert!(metrics.contains("Port for the Prometheus metrics listener"));
    assert!(metrics.contains("[default: 9090]"));
}

#[test]
fn cli_accepts_all_phase_five_flags() {
    use clap::Parser;
    use eia::config::{Cli, PolicyChoice};
    let cli = Cli::try_parse_from([
        "eia",
        "--host",
        "0.0.0.0",
        "--port",
        "6380",
        "--metrics-port",
        "9091",
        "--max-entries",
        "10",
        "--max-bytes",
        "4096",
        "--eviction-policy",
        "lru",
        "--initial-freq",
        "0",
        "--ms-to-microusd",
        "8",
        "--default-lease-timeout-ms",
        "100",
        "--wait-retry-ms",
        "20",
    ])
    .unwrap();
    assert_eq!(cli.host, "0.0.0.0");
    assert_eq!((cli.port, cli.metrics_port), (6380, 9091));
    assert_eq!(cli.eviction_policy, PolicyChoice::Lru);
    assert_eq!(cli.state_config().cache.max_entries, 10);
    assert_eq!(cli.state_config().cache.max_bytes, 4096);
    assert_eq!(cli.state_config().initial_freq, 0);
    assert_eq!(cli.state_config().ms_to_microusd, Some(8));
    assert_eq!(cli.state_config().default_lease_timeout_ms, 100);
    assert_eq!(cli.state_config().wait_retry_ms, 20);
    assert!(Cli::try_parse_from(["eia", "--initial-freq", "2"]).is_err());
}

#[tokio::test]
async fn tokio_runtime_sweeps_expired_keys_leases_and_get_only_pending() {
    let cfg = StateConfig {
        cache: CacheConfig {
            max_entries: 4,
            max_bytes: 1000,
        },
        default_lease_timeout_ms: 10,
        pending_miss_ttl: Duration::from_millis(10),
        ..Default::default()
    };
    let server = start_with_config(cfg).await;
    let mut c = Client::connect(server.addr).await;
    c.call(&["SET", "ttl", "v", "PX", "10"]).await;
    c.call(&["CACHE.LEASE.ACQUIRE", "lease", "10"]).await;
    c.call(&["GET", "get-only"]).await;
    timeout(Duration::from_secs(2), async {
        loop {
            let done = {
                let guard = server.state.lock().unwrap();
                guard.cache().entry_count() == 0
                    && guard.shadow().entry_count() == 0
                    && guard.active_lease_count() == 0
                    && guard.pending_count() == 0
            };
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("runtime sweep timeout");
}

async fn http(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request).await.unwrap();
    let mut response = Vec::new();
    let result = timeout(Duration::from_secs(3), stream.read_to_end(&mut response))
        .await
        .unwrap();
    if let Err(error) = result {
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
        assert!(!response.is_empty(), "connection reset before HTTP reply");
    }
    String::from_utf8(response).unwrap()
}

#[tokio::test]
async fn metrics_endpoint_status_content_type_values_and_404() {
    let server = start(3, 1000).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::clone(&server.state);
    let metrics = tokio::spawn(async move {
        eia::metrics::run(listener, state).await.unwrap();
    });
    let mut c = Client::connect(server.addr).await;
    assert_eq!(c.call(&["GET", "k"]).await, Frame::Bulk(None));
    let token = token(c.call(&["CACHE.LEASE.ACQUIRE", "k"]).await);
    c.call(&["CACHE.LEASE.ACQUIRE", "k"]).await;
    c.call(&[
        "CACHE.LEASE.COMMIT",
        "k",
        &token.to_string(),
        "v",
        "COST_MICROUSD",
        "7",
    ])
    .await;
    let response = http(addr, b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(response.contains("Content-Type: text/plain; version=0.0.4\r\n"));
    let body = response.split("\r\n\r\n").nth(1).unwrap();
    let names = [
        "eia_production_hits_total",
        "eia_production_misses_total",
        "eia_shadow_lru_hits_total",
        "eia_shadow_lru_misses_total",
        "eia_production_cost_micro_usd_total",
        "eia_shadow_lru_cost_micro_usd_total",
        "eia_eviction_savings_micro_usd",
        "eia_stampede_avoided_micro_usd_total",
        "eia_coalesced_waits_total",
        "eia_contended_lease_commits_total",
        "eia_lease_token_refusals_total",
        "eia_evictions_total",
        "eia_expirations_total",
        "eia_entries_current",
        "eia_memory_bytes_current",
        "eia_shadow_metadata_bytes_current",
        "eia_active_leases_current",
        "eia_pending_read_observations_current",
    ];
    for name in names {
        assert!(body.contains(&format!("{name} ")), "missing {name}");
    }
    assert!(body.contains("# TYPE eia_eviction_savings_micro_usd gauge\n"));
    assert!(body.contains("eia_production_misses_total 2\n"));
    assert!(body.contains("eia_production_cost_micro_usd_total 7\n"));
    assert!(body.contains("eia_stampede_avoided_micro_usd_total 7\n"));
    assert!(body.contains("eia_coalesced_waits_total 1\n"));
    assert!(body.contains("# TYPE eia_contended_lease_commits_total counter\n"));
    assert!(body.contains("eia_contended_lease_commits_total 1\n"));
    assert_eq!(
        json(c.call(&["COST.STATS"]).await)["contended_lease_commits"],
        1
    );
    assert_eq!(c.call(&["COST.STATS", "RESET"]).await, Frame::simple("OK"));
    assert_eq!(
        json(c.call(&["COST.STATS"]).await)["contended_lease_commits"],
        0
    );
    let reset_metrics = http(addr, b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
    assert!(reset_metrics.contains("eia_contended_lease_commits_total 0\n"));
    assert!(body.contains("eia_lease_token_refusals_total 0\n"));
    assert!(body.contains("eia_entries_current 1\n"));
    assert!(body.contains("eia_memory_bytes_current 66\n"));
    assert!(body.contains("eia_active_leases_current 0\n"));
    assert!(
        http(addr, b"GET /other HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .starts_with("HTTP/1.1 404 Not Found")
    );
    let oversized = format!("GET /metrics HTTP/1.1\r\nX: {}\r\n\r\n", "x".repeat(9000));
    assert!(
        http(addr, oversized.as_bytes())
            .await
            .starts_with("HTTP/1.1 400 Bad Request")
    );
    metrics.abort();
}

#[tokio::test]
async fn invalid_stats_subcommand_and_arity_keep_connection_open() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;

    error(c.call(&["COST.STATS", "NOPE"]).await);
    error(c.call(&["COST.STATS", "TOPKEYS", "1", "2"]).await);
    let stats = json(c.call(&["COST.STATS"]).await);
    assert_eq!(stats["production"]["hit_ratio"], 0.0);
}

#[tokio::test]
async fn stats_reset_preserves_entries_classes_leases_and_topkeys_sorting() {
    let server = start(20, 4000).await;
    let mut c = Client::connect(server.addr).await;
    let empty = json(c.call(&["COST.STATS"]).await);
    assert_eq!(empty["production"]["hit_ratio"], 0.0);
    assert_eq!(empty["savings_rate_pct"], 0.0);
    c.call(&["COST.CLASS.SET", "class", "10"]).await;
    for n in 0..12 {
        c.call(&[
            "SET",
            &format!("key{n:02}"),
            "v",
            "COST_MICROUSD",
            &n.to_string(),
        ])
        .await;
    }
    let default = json(c.call(&["COST.STATS", "TOPKEYS"]).await);
    assert_eq!(default.as_array().unwrap().len(), 10);
    assert_eq!(default[0]["cost_micro_usd"], 11);
    assert_eq!(default[9]["cost_micro_usd"], 2);
    let top = json(c.call(&["COST.STATS", "TOPKEYS", "2"]).await);
    assert_eq!(top.as_array().unwrap().len(), 2);
    assert_eq!(top[1]["cost_micro_usd"], 10);
    assert_eq!(
        json(c.call(&["COST.STATS", "TOPKEYS", "0"]).await),
        Value::Array(vec![])
    );
    error(c.call(&["COST.STATS", "TOPKEYS", "-1"]).await);
    error(c.call(&["COST.STATS", "TOPKEYS", "nope"]).await);
    let lease = token(c.call(&["CACHE.LEASE.ACQUIRE", "pending"]).await);
    c.call(&["GET", "key11"]).await;
    assert_eq!(c.call(&["COST.STATS", "RESET"]).await, Frame::simple("OK"));
    assert_eq!(json(c.call(&["COST.STATS"]).await)["production"]["hits"], 0);
    assert_eq!(c.call(&["GET", "key11"]).await, b("v"));
    assert_eq!(
        json(c.call(&["COST.CLASS.GET", "class"]).await)["micro_usd"],
        10
    );
    assert!(
        matches!(c.call(&["CACHE.LEASE.STATUS","pending"]).await,Frame::Array(ref v) if v[0]==b("ACTIVE"))
    );
    assert_eq!(
        c.call(&["CACHE.LEASE.COMMIT", "pending", &lease.to_string(), "v"])
            .await,
        Frame::simple("OK")
    );
    assert_eq!(
        json(c.call(&["COST.STATS", "CLASSES"]).await)[0]["name"],
        "class"
    );
}

#[tokio::test]
async fn empty_command_array_errors_and_connection_stays_usable() {
    let server = start(10, 1000).await;
    let mut c = Client::connect(server.addr).await;
    c.raw(b"*0\r\n").await;
    assert_eq!(
        c.read().await,
        Frame::Error("ERR expected nonempty command array".into())
    );
    assert_eq!(c.call(&["PING"]).await, Frame::simple("PONG"));
}
