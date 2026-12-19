//! SB-11: the `load` subcommand drives every (transport, shape) cell against
//! a loopback server with zero failures, and rejects invalid flag mixes.
//! Fails if any cell errors, reports failures/timeouts, or accepts invalid
//! TLS pairs, TLS on plaintext loopback, or BenchmarkService flag mixes.
//! The quick client also checks streaming RPC and message counts on both transports.

use std::process::{Command, Stdio};
use std::time::Duration;

fn run_load(args: &[&str]) -> (i32, String) {
    let binary = env!("CARGO_BIN_EXE_rpc-bench");
    let mut cmd = Command::new(binary);
    cmd.arg("load").arg("--quick").args(args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn rpc-bench load");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        match child.try_wait().expect("poll load child") {
            Some(status) => {
                let out = child.wait_with_output().expect("read load output");
                let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&out.stderr));
                return (status.code().unwrap_or(-1), text);
            }
            None => {
                if std::time::Instant::now() > deadline {
                    child.kill().expect("kill hung load child");
                    let out = child.wait_with_output().expect("read load output");
                    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                    text.push_str(&String::from_utf8_lossy(&out.stderr));
                    panic!("load {args:?} hung past 60s: {text}");
                }
                std::thread::park_timeout(Duration::from_millis(50));
            }
        }
    }
}

/// Parse `successes=N failures=M timeouts=K queue_overflows=J` from load output.
fn counters(text: &str) -> (u64, u64, u64, u64) {
    let mut successes = None;
    let mut failures = None;
    let mut timeouts = None;
    let mut overflows = None;
    for kv in text.split_whitespace() {
        let (k, v) = match kv.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        let n: u64 = match v.parse() {
            Ok(n) => n,
            Err(_) => continue,
        };
        match k {
            "successes" => successes = Some(n),
            "failures" => failures = Some(n),
            "timeouts" => timeouts = Some(n),
            "queue_overflows" => overflows = Some(n),
            _ => {}
        }
    }
    (
        successes.expect("load printed successes"),
        failures.expect("load printed failures"),
        timeouts.expect("load printed timeouts"),
        overflows.expect("load printed queue_overflows"),
    )
}

fn assert_clean_cell(args: &[&str]) {
    let (code, text) = run_load(args);
    assert_eq!(code, 0, "load {args:?} exited {code}: {text}");
    let (successes, failures, timeouts, overflows) = counters(&text);
    assert!(successes > 0, "load {args:?} reported no successes: {text}");
    assert_eq!(failures, 0, "load {args:?} failures: {text}");
    assert_eq!(timeouts, 0, "load {args:?} timeouts: {text}");
    assert_eq!(overflows, 0, "load {args:?} overflows: {text}");
}

#[test]
fn load_native_unary_cells() {
    assert_clean_cell(&["--transport=native"]);
    assert_clean_cell(&[
        "--transport=native",
        "--req-bytes=1024",
        "--resp-bytes=1024",
    ]);
    assert_clean_cell(&[
        "--transport=native",
        "--req-bytes=65536",
        "--resp-bytes=65536",
    ]);
    assert_clean_cell(&["--transport=native", "--benchmark-service"]);
}

#[test]
fn load_native_streaming_cells() {
    assert_clean_cell(&[
        "--transport=native",
        "--shape=server_stream",
        "--stream-msgs=8",
        "--resp-bytes=16",
    ]);
    assert_clean_cell(&[
        "--transport=native",
        "--shape=bidi",
        "--stream-msgs=4",
        "--resp-bytes=16",
    ]);
    assert_clean_cell(&[
        "--transport=native",
        "--shape=client_stream",
        "--stream-msgs=4",
        "--req-bytes=1024",
    ]);
}

#[test]
fn load_large_payload_loopback() {
    // 8 MiB unary up+down against the loopback server with raised limits.
    assert_clean_cell(&[
        "--transport=native",
        "--req-bytes=8388608",
        "--resp-bytes=8388608",
        "--max-message-size=16777216",
    ]);
    // 8x1 MiB client-streaming upload in one RPC.
    assert_clean_cell(&[
        "--transport=native",
        "--shape=client_stream",
        "--stream-msgs=8",
        "--req-bytes=1048576",
        "--max-message-size=16777216",
    ]);
    // Tonic client over the same loopback at 1 MiB.
    assert_clean_cell(&[
        "--transport=tonic",
        "--shape=client_stream",
        "--stream-msgs=4",
        "--req-bytes=1048576",
        "--max-message-size=16777216",
    ]);
}

#[test]
fn load_tonic_cells_against_native_loopback() {
    assert_clean_cell(&["--transport=tonic", "--resp-bytes=1024"]);
    assert_clean_cell(&[
        "--transport=tonic",
        "--shape=server_stream",
        "--stream-msgs=8",
        "--resp-bytes=16",
    ]);
    assert_clean_cell(&[
        "--transport=tonic",
        "--shape=bidi",
        "--stream-msgs=4",
        "--resp-bytes=16",
    ]);
}

fn tls_data() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pbrs-grpc/tests/tls_data")
}

fn read_ready_port(child: &mut std::process::Child) -> u16 {
    use std::io::BufRead as _;
    let stdout = child.stdout.take().expect("server stdout pipe");
    let mut reader = std::io::BufReader::new(stdout);
    // The server prints READY immediately or exits; EOF means it died.
    for _ in 0..50 {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if let Some(rest) = line.strip_prefix("READY ") {
                    for kv in rest.split_whitespace() {
                        if let Some(value) = kv.strip_prefix("port=")
                            && let Ok(port) = value.parse::<u16>()
                        {
                            return port;
                        }
                    }
                }
            }
            Err(e) => {
                child.kill().ok();
                panic!("reading server stdout: {e}");
            }
        }
        if let Some(status) = child.try_wait().expect("poll server") {
            panic!("server exited {status} before READY");
        }
    }
    child.kill().ok();
    panic!("server never printed READY");
}

#[test]
fn load_tls_unary_against_tls_server() {
    let data = tls_data();
    let cert = data.join("server.crt");
    let key = data.join("server.key");
    let ca = data.join("ca.crt");
    for path in [&cert, &key, &ca] {
        assert!(path.is_file(), "missing test cert {}", path.display());
    }

    let binary = env!("CARGO_BIN_EXE_rpc-bench");
    let mut server = Command::new(binary)
        .arg("server")
        .arg("--transport=native")
        .arg("--port=0")
        .arg("--timeout-secs=30")
        .arg(format!("--tls-cert={}", cert.display()))
        .arg(format!("--tls-key={}", key.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn TLS server");
    let port = read_ready_port(&mut server);

    // Verified TLS load: zero failures.
    let out = Command::new(binary)
        .arg("load")
        .arg("--quick")
        .arg(format!("--server_addr=127.0.0.1:{port}"))
        .arg("--resp-bytes=1024")
        .arg(format!("--tls-ca={}", ca.display()))
        .arg("--tls-server-name=localhost")
        .output()
        .expect("run TLS load");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    server.kill().ok();
    let _ = server.wait();
    assert!(out.status.success(), "TLS load failed: {text}");
    let (successes, failures, timeouts, _) = counters(&text);
    assert!(successes > 0, "TLS load no successes: {text}");
    assert_eq!(failures, 0, "TLS load failures: {text}");
    assert_eq!(timeouts, 0, "TLS load timeouts: {text}");

    // Wrong server name must fail verification, not silently connect.
    let mut server = Command::new(binary)
        .arg("server")
        .arg("--transport=native")
        .arg("--port=0")
        .arg("--timeout-secs=30")
        .arg(format!("--tls-cert={}", cert.display()))
        .arg(format!("--tls-key={}", key.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn TLS server");
    let port = read_ready_port(&mut server);
    let out = Command::new(binary)
        .arg("load")
        .arg("--quick")
        .arg(format!("--server_addr=127.0.0.1:{port}"))
        .arg(format!("--tls-ca={}", ca.display()))
        .arg("--tls-server-name=wrong.example")
        .output()
        .expect("run TLS load with wrong name");
    server.kill().ok();
    let _ = server.wait();
    assert!(
        !out.status.success(),
        "wrong-name TLS load must fail verification"
    );
}

#[test]
fn server_rejects_invalid_tls_mixes() {
    let binary = env!("CARGO_BIN_EXE_rpc-bench");
    // Half a pair.
    let out = Command::new(binary)
        .arg("server")
        .arg("--tls-cert=/tmp/x.crt")
        .arg("--timeout-secs=2")
        .output()
        .expect("run server");
    assert_eq!(out.status.code(), Some(2));
    // tonic + TLS.
    let out = Command::new(binary)
        .arg("server")
        .arg("--transport=tonic")
        .arg("--tls-cert=/tmp/x.crt")
        .arg("--tls-key=/tmp/x.key")
        .arg("--timeout-secs=2")
        .output()
        .expect("run server");
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(text.contains("native-only"), "tonic+tls: {text}");
}

#[test]
fn load_rejects_invalid_flag_mixes() {
    // Unknown shape exits 2 with a parse error.
    let (code, text) = run_load(&["--shape=all"]);
    assert_eq!(code, 2, "shape=all: {text}");
    assert!(text.contains("unknown load shape"), "shape=all: {text}");

    // Half a TLS pair exits 2.
    let (code, text) = run_load(&["--tls-ca=/tmp/ca.pem"]);
    assert_eq!(code, 2, "tls-ca alone: {text}");

    // Tonic TLS is supported, but needs an explicit TLS server endpoint.
    let (code, text) = run_load(&[
        "--transport=tonic",
        "--tls-ca=/tmp/ca.pem",
        "--tls-server-name=localhost",
    ]);
    assert_eq!(code, 1, "tonic TLS loopback: {text}");
    assert!(
        text.contains("TLS needs an explicit --server_addr: the loopback server is plaintext-only"),
        "tonic TLS loopback: {text}"
    );

    // TLS without an explicit server is rejected before bind.
    let (code, text) = run_load(&["--tls-ca=/tmp/ca.pem", "--tls-server-name=localhost"]);
    assert_eq!(code, 1, "tls loopback: {text}");
    assert!(text.contains("plaintext-only"), "tls loopback: {text}");
}

#[test]
fn load_rejects_nonfinite_and_unrepresentable_timing_without_panicking() {
    for flag in ["--rate", "--duration-secs", "--latency-rtt-ms"] {
        for value in ["NaN", "inf", "-inf", "1e300"] {
            let arg = format!("{flag}={value}");
            let (code, text) = run_load(&[&arg]);
            assert_eq!(code, 2, "{arg}: {text}");
            assert!(!text.contains("panicked"), "{arg}: {text}");
        }
    }
    for arg in ["--rate=1e-300", "--duration-secs=1e-300"] {
        let (code, text) = run_load(&[arg]);
        assert_eq!(code, 2, "{arg}: {text}");
    }
}

struct StopServer(std::process::Child);

impl Drop for StopServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "synchronous CLI test reads its saved report outside an async runtime"
)]
fn failed_rpc_validation_exits_nonzero_after_saving_complete_metrics() {
    let binary = env!("CARGO_BIN_EXE_rpc-bench");
    let mut server = StopServer(
        Command::new(binary)
            .args(["load-server", "--transport=native", "--port=0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start identity-only response server"),
    );
    let port = read_ready_port(&mut server.0);
    for (transport, codec) in [
        ("native", "pbrs"),
        ("native", "prost"),
        ("tonic", "pbrs"),
        ("tonic", "prost"),
    ] {
        let report = std::env::temp_dir().join(format!(
            "pbrs-load-failure-{}-{transport}-{codec}.json",
            std::process::id(),
        ));
        let out = Command::new(binary)
            .args([
                "load",
                "--duration-secs=0.05",
                "--max-in-flight=1",
                "--compression=gzip",
            ])
            .arg(format!("--transport={transport}"))
            .arg(format!("--codec={codec}"))
            .arg(format!("--server_addr=127.0.0.1:{port}"))
            .arg(format!("--output={}", report.display()))
            .output()
            .expect("run mismatched response encoding");
        let saved = std::fs::read(&report).expect("failed run must save its report");
        std::fs::remove_file(report).expect("remove test report");
        let metrics: serde_json::Value = serde_json::from_slice(&saved).expect("parse report");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(1), "{transport}/{codec}: {text}");
        assert!(text.contains("load run failed"), "{text}");
        assert!(metrics["failed_rpcs"].as_u64().unwrap() > 0, "{metrics}");
        assert_eq!(metrics["successful_rpcs"], 0);
        assert_eq!(metrics["offered_rpcs"], metrics["dispatched_rpcs"]);
        assert_eq!(metrics["dispatched_rpcs"], metrics["completed_rpcs"]);
        assert_eq!(metrics["completed_rpcs"], metrics["failed_rpcs"]);
        assert_eq!(metrics["unstarted_rpcs"], 0);
        assert_eq!(metrics["unfinished_rpcs"], 0);
    }
}

#[test]
fn load_native_prost_and_pipelined_cells() {
    for transport in ["--transport=native", "--transport=tonic"] {
        for codec in ["--codec=pbrs", "--codec=prost"] {
            for shape in [
                "--shape=unary",
                "--shape=server_stream",
                "--shape=client_stream",
                "--shape=bidi",
                "--shape=bidi_pipelined",
            ] {
                assert_clean_cell(&[
                    transport,
                    codec,
                    shape,
                    "--stream-msgs=16",
                    "--req-bytes=65536",
                    "--resp-bytes=65536",
                    "--max-in-flight=1",
                ]);
            }
        }
    }
}

#[test]
fn pbrs_noise_checks_both_directions_and_only_records_valid_first_replies() {
    // Upload has only a count in its response. An empty request on the
    // download isolates client-side validation of the first reply.
    for (shape, size) in [("client_stream", 37), ("server_stream", 0)] {
        let req = format!("--req-bytes={size}");
        let fixture = [
            "--codec=pbrs",
            "--payload-pattern=noise",
            &req,
            "--resp-bytes=83",
        ];
        for peer in ["native", "tonic"] {
            let mut server = StopServer(
                Command::new(env!("CARGO_BIN_EXE_rpc-bench"))
                    .args(["load-server", "--payload-seed=7"])
                    .args(fixture)
                    .arg(format!("--transport={peer}"))
                    .stdout(Stdio::piped())
                    .spawn()
                    .expect("start pbrs noise server"),
            );
            let port = read_ready_port(&mut server.0);
            for client in ["native", "tonic"] {
                for seed in [7, 8] {
                    let addr = format!("--server_addr=127.0.0.1:{port}");
                    let transport = format!("--transport={client}");
                    let pattern = format!("--payload-seed={seed}");
                    let call = format!("--shape={shape}");
                    let mut args = fixture.to_vec();
                    args.extend([
                        &addr,
                        &transport,
                        &pattern,
                        &call,
                        "--stream-msgs=3",
                        "--rpc-count=1",
                    ]);
                    if shape == "server_stream" {
                        args.push("--first-response-latency");
                    }
                    let (code, text) = run_load(&args);
                    let valid = seed == 7;
                    assert_eq!(code, if valid { 0 } else { 1 }, "{args:?}: {text}");
                    assert_eq!(
                        counters(&text),
                        if valid { (1, 0, 0, 0) } else { (0, 1, 0, 0) },
                        "{text}"
                    );
                    assert_eq!(
                        text.contains("first_response_latency_nanos: samples=1"),
                        valid && shape == "server_stream",
                        "{text}"
                    );
                }
            }
        }
    }
}

#[test]
fn open_loop_counts_arrivals_by_due_time() {
    for transport in ["--transport=native", "--transport=tonic"] {
        for (distribution, rate, duration, expected) in [
            ("constant", "8000", "0.004", 32),
            // With this seed arrivals 11 and 12 fall at 2,316,648 and 2,529,998 ns.
            ("poisson", "5000", "0.0025", 11),
        ] {
            let (code, text) = run_load(&[
                transport,
                "--codec=prost",
                "--warmup-rpcs=1",
                &format!("--distribution={distribution}"),
                &format!("--rate={rate}"),
                &format!("--duration-secs={duration}"),
                "--seed=104372539623704",
            ]);
            assert_eq!(code, 0, "{text}");
            assert!(text.contains(&format!("duration={duration}s,")), "{text}");
            assert_eq!(counters(&text), (expected, 0, 0, 0), "{text}");
        }
    }
}

#[test]
fn fixed_rpc_count_is_exact_and_cannot_pass_on_partial_work() {
    for transport in ["--transport=native", "--transport=tonic"] {
        for codec in ["--codec=pbrs", "--codec=prost"] {
            let (code, text) = run_load(&[transport, codec, "--rpc-count=17", "--duration-secs=5"]);
            assert_eq!(code, 0, "{text}");
            assert_eq!(counters(&text), (17, 0, 0, 0));
        }
    }
    let (code, text) = run_load(&["--rpc-count=1000000", "--duration-secs=0.000001"]);
    assert_eq!(code, 1, "incomplete fixed count must fail: {text}");
    for value in ["--rpc-count=0", "--rpc-count=-1", "--rpc-count=1000001"] {
        assert_eq!(run_load(&[value]).0, 2);
    }
}
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "synchronous CLI test reads its saved report outside an async runtime"
)]
fn bounded_offer_trace_excludes_warmup_and_preserves_rejected_calls() {
    let mut server = StopServer(
        Command::new(env!("CARGO_BIN_EXE_rpc-bench"))
            .args([
                "load-server",
                "--transport=tonic",
                "--codec=prost",
                "--reply-gap-ms=100",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let port = read_ready_port(&mut server.0);
    for client in ["native", "tonic"] {
        let report =
            std::env::temp_dir().join(format!("pbrs-offers-{}-{client}.json", std::process::id()));
        let (exit, text) = run_load(&[
            &format!("--server_addr=127.0.0.1:{port}"),
            &format!("--transport={client}"),
            "--codec=prost",
            "--shape=server_stream",
            "--stream-msgs=2",
            "--resp-bytes=64",
            "--warmup-rpcs=1",
            "--rate=10000",
            "--rpc-count=32",
            "--max-in-flight=1",
            "--duration-secs=5",
            "--trace-offers=8",
            "--first-response-latency",
            "--trace-overflow",
            &format!("--output={}", report.display()),
        ]);
        assert_eq!(exit, 1, "{text}");
        let m: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        std::fs::remove_file(report).unwrap();
        assert_eq!(m["warmup_successful_rpcs"], 1);
        assert_eq!(m["offered_rpcs"], 32);
        assert_eq!(m["queue_overflows"], m["unstarted_rpcs"]);
        assert_eq!(
            m["successful_rpcs"].as_u64().unwrap() + m["queue_overflows"].as_u64().unwrap(),
            32
        );
        let trace = &m["offer_trace"];
        assert_eq!(trace["max_in_flight"], 1);
        assert_eq!(trace["limit"], 8);
        assert_eq!(trace["omitted"], 24);
        // The prefix is capped, while the aggregate covers every overflow.
        let groups = trace["rejections"].as_object().unwrap();
        let rejected: u64 = groups
            .values()
            .flat_map(|group| group.as_object().unwrap().values())
            .map(|count| count.as_u64().unwrap())
            .sum();
        assert_eq!(rejected, m["queue_overflows"].as_u64().unwrap());
        let offers = trace["offers"].as_array().unwrap();
        assert_eq!(offers.len(), 8);
        assert_eq!(offers[0]["admitted"], true);
        assert_eq!(offers[0]["permits_before"], 1);
        let missed = offers.iter().position(|o| o["admitted"] == false).unwrap();
        let first = &trace["first_overflow"];
        assert_eq!(first["offer_index"], missed);
        assert_eq!(first["offered_ns"], offers[missed]["offered_ns"]);
        assert_eq!(first["holders"].as_array().unwrap().len(), 1);
        let holder = &first["holders"][0];
        let occupied = &offers[missed - 1];
        assert_eq!(holder["offer_index"], missed - 1);
        assert_eq!(holder["task_start_ns"], occupied["task_start_ns"]);
        assert_eq!(holder["task_finish_ns"], occupied["task_finish_ns"]);
        let times = [
            "scheduled_ns",
            "offered_ns",
            "admitted_ns",
            "task_start_ns",
            "first_reply_ns",
            "task_finish_ns",
            "permit_released_ns",
        ]
        .map(|key| holder[key].as_u64().unwrap());
        assert!(times.is_sorted());
        assert_eq!(m["first_response_samples"], m["successful_rpcs"]);
        for (index, offer) in offers.iter().enumerate() {
            assert_eq!(offer["scheduled_ns"], index * 100_000);
            if offer["admitted"] == true {
                let started = offer["task_start_ns"].as_u64().unwrap();
                assert!(started >= offer["offered_ns"].as_u64().unwrap());
                assert_eq!(offer["outcome"], "success");
                let finished = offer["task_finish_ns"].as_u64().unwrap();
                assert!(finished >= started);
                assert!(finished <= m["duration_nanos"].as_u64().unwrap());
            } else {
                assert_eq!(offer["permits_before"], 0);
                assert_eq!(offer["outcome"], "rejected");
                assert!(offer["task_start_ns"].is_null());
                assert!(offer["task_finish_ns"].is_null());
            }
        }
    }
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "synchronous CLI test reads its saved report outside an async runtime"
)]
fn reply_gap_delivers_the_first_reply_before_completion_on_both_transports() {
    for (peer, direct) in [
        ("native", false),
        ("tonic", false),
        ("native", true),
        ("tonic", true),
    ] {
        let mut server = StopServer(
            Command::new(env!("CARGO_BIN_EXE_rpc-bench"))
                .args([
                    "load-server",
                    "--codec=prost",
                    "--reply-gap-ms=200",
                    "--timeout-secs=30",
                ])
                .args(direct.then_some("--direct-replies"))
                .arg(format!("--transport={peer}"))
                .stdout(Stdio::piped())
                .spawn()
                .expect("start paced server"),
        );
        let port = read_ready_port(&mut server.0);
        for client in ["native", "tonic"] {
            let report = std::env::temp_dir().join(format!(
                "pbrs-reply-gap-{}-{peer}-{client}.json",
                std::process::id()
            ));
            let (exit, text) = run_load(&[
                &format!("--server_addr=127.0.0.1:{port}"),
                &format!("--transport={client}"),
                "--codec=prost",
                "--shape=server_stream",
                "--stream-msgs=2",
                "--resp-bytes=64",
                "--distribution=constant",
                "--rate=100",
                "--rpc-count=1",
                "--max-in-flight=1",
                "--duration-secs=5",
                "--first-response-latency",
                &format!("--output={}", report.display()),
            ]);
            assert_eq!(exit, 0, "{client} client / {peer} server: {text}");
            let metrics: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&report).expect("read report")).unwrap();
            std::fs::remove_file(report).expect("remove report");
            assert_eq!(metrics["successful_rpcs"], 1, "{metrics}");
            assert_eq!(metrics["first_response_samples"], 1, "{metrics}");
            assert!(metrics.get("offer_trace").is_none());
            let first = metrics["first_response_latency_nanos"]["p50_nanos"]
                .as_u64()
                .unwrap();
            let complete = metrics["e2e_latency_nanos"]["p50_nanos"].as_u64().unwrap();
            // The first offer is due at time zero. The only RPC finishes
            // during drain, so the throughput window must include it.
            assert!(
                metrics["duration_nanos"].as_u64().unwrap() >= complete,
                "{client} / {peer}: {metrics}"
            );
            assert!(metrics["throughput_qps"].as_f64().unwrap() <= 1e9 / complete as f64);
            // One RPC, two messages and one 200 ms gap. Allow half the gap for
            // client scheduling, while requiring visible progress before the last reply.
            assert!(
                complete.saturating_sub(first) >= 100_000_000,
                "{client} / {peer}: {metrics}"
            );
        }
    }
}

fn control(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rpc-bench"))
        .arg("load-control")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn generator_control_reports_tasks_without_rpc_results() {
    assert!(String::from_utf8_lossy(&control(&["--help"]).stdout).contains("load-control"));
    for distribution in ["--distribution=constant", "--distribution=poisson"] {
        let mut args = vec![
            distribution,
            "--rate=1000",
            "--rpc-count",
            "8",
            "--max-in-flight=8",
        ];
        if distribution.ends_with("poisson") {
            args.push("--seed=1234");
        }
        let out = control(&args);
        assert!(out.status.success(), "{out:?}");
        let m: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(m["kind"], "generator_control");
        assert_eq!(m["distribution"], distribution.split_once('=').unwrap().1);
        if distribution.ends_with("poisson") {
            assert_eq!(m["seed"], 1234);
        } else {
            assert!(m["seed"].is_null());
        }
        assert_eq!(m["offered_tasks"], 8);
        assert_eq!(m["completed_tasks"], 8);
        assert_eq!(m["rejected_tasks"], 0);
        assert_eq!(m["unfinished_tasks"], 0);
        assert!(m["scheduling_lag_nanos"]["p99"].is_u64());
        for key in [
            "successful_rpcs",
            "attempted_rpcs",
            "throughput_qps",
            "e2e_latency_nanos",
        ] {
            assert!(m.get(key).is_none(), "{key}");
        }
    }
}

#[test]
fn generator_control_preserves_short_schedules_and_rejects_mixed_roles() {
    let out = control(&["--rate=1", "--duration-secs=0.000001", "--rpc-count=2"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let m: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(m["offered_tasks"], 1);
    assert_eq!(m["requested_tasks"], 2);
    assert_eq!(m["completed_tasks"], 1);
    for extra in [
        "--transport=native",
        "--server_addr=127.0.0.1:1",
        "--rate=1",
        "--seed=42",
        "--distribution=closed",
        "--max-in-flight",
        "--trace-offers=8",
    ] {
        let out = control(&["--rate=1000", "--rpc-count=2", extra]);
        assert_eq!(out.status.code(), Some(2), "{extra}: {out:?}");
        assert!(out.stdout.is_empty());
    }
    for args in [
        &["--rate=1000"][..],
        &["--rpc-count=2"],
        &["--rate=NaN", "--rpc-count=2"],
        &["--rate=1000", "--rpc-count=1000001"],
        &["--rate=1000", "--rpc-count=2", "--duration-secs=0"],
        &[
            "--rate=1000",
            "--rpc-count=2",
            &format!("--max-in-flight={}", usize::MAX),
        ],
    ] {
        let out = control(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn generator_control_keeps_the_seeded_schedule_and_marks_a_truncated_prefix() {
    // Same Poisson vector as open_loop_counts_arrivals_by_due_time.
    let out = control(&[
        "--distribution=poisson",
        "--seed=104372539623704",
        "--rate=5000",
        "--duration-secs=0.0025",
        "--rpc-count=64",
    ]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let m: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(m["offered_tasks"], 11);
    assert!(m["first_unoffered_ns"].is_null());

    // More overdue slots than the generator is allowed to catch up.
    let out = control(&[
        "--rate=1000000000",
        "--duration-secs=0.00001",
        "--rpc-count=10000",
        "--max-in-flight=1",
    ]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let m: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let offered = m["offered_tasks"].as_u64().unwrap();
    assert!((4096..10000).contains(&offered));
    assert_eq!(m["first_unoffered_ns"], offered);
    assert_eq!(m["completed_tasks"], m["dispatched_tasks"]);
    assert_eq!(
        offered,
        m["dispatched_tasks"].as_u64().unwrap() + m["rejected_tasks"].as_u64().unwrap()
    );
}

#[test]
fn quick_client_counts_one_rpc_per_streaming_round() {
    let binary = env!("CARGO_BIN_EXE_rpc-bench");
    let mut server = StopServer(
        Command::new(binary)
            .args([
                "server",
                "--transport=native",
                "--port=0",
                "--timeout-secs=60",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start loopback peer"),
    );
    let port = read_ready_port(&mut server.0);
    for transport in ["native", "tonic"] {
        let out = Command::new(binary)
            .args([
                "client",
                "--quick",
                "--shape=stream,ping_pong,upload",
                "--json",
            ])
            .arg(format!("--server_addr=127.0.0.1:{port}"))
            .arg(format!("--transport={transport}"))
            .env_remove("BENCH_REPORT_PATH")
            .output()
            .expect("run quick streaming client");
        assert!(
            out.status.success(),
            "{transport}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // The client prints human-readable summaries around the JSON object.
        let text = String::from_utf8(out.stdout).expect("client stdout");
        let start = text.find('{').expect("report start");
        let end = text.rfind('}').expect("report end");
        let report: serde_json::Value =
            serde_json::from_str(&text[start..=end]).expect("client report");
        let runs = report["runs"].as_array().expect("benchmark runs");
        assert_eq!(runs.len(), 6);
        for (shape, sent, received, request, response) in [
            ("server_streaming", 1, 20, 0, 1024),
            ("bidi_streaming", 8, 8, 0, 0),
            ("client_streaming", 20, 1, 1024, 0),
        ] {
            for round in 0..2 {
                let run = runs
                    .iter()
                    .find(|r| {
                        r["scenario"]["rpc_type"] == shape
                            && r["config"]["repetition_index"] == round
                    })
                    .unwrap_or_else(|| panic!("missing {transport} {shape} round {round}"));
                assert_eq!(run["transport"], transport);
                let m = &run["metrics"];
                assert_eq!(m["attempted_rpcs"], 1);
                assert_eq!(m["successful_rpcs"], 1);
                assert_eq!(m["failed_rpcs"], 0);
                assert_eq!(run["start_end"]["warmup_completed"], round != 0);
                assert_eq!(run["scenario"]["request_size_bytes"], request);
                assert_eq!(run["scenario"]["response_size_bytes"], response);
                assert_eq!(m["messages_sent"], sent);
                assert_eq!(m["messages_received"], received);
                assert_eq!(m["bytes_sent"], sent * request);
                assert_eq!(m["bytes_received"], received * response);
                assert_eq!(m["duration_nanos"], run["start_end"]["duration_nanos"]);
                let ns = m["duration_nanos"].as_f64().expect("duration");
                let qps = m["throughput_qps"].as_f64().expect("RPC/s");
                // Allow floating-point roundoff through the JSON conversion.
                assert!((qps * ns / 1e9 - 1.0).abs() < 1e-12, "{m}");
            }
        }
    }
}
