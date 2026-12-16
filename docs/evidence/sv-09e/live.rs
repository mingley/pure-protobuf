// Append to prep-srv.rs and dispatch "live-client" to live_client(&args).
type LiveData = pbrs_grpc::HelloRequest;
type LivePair = (
    pbrs_grpc::StreamSender<LiveData>,
    pbrs_grpc::Streaming<LiveData>,
);
const LIVE_PATH: &str = "/test.Echo/Bidi";

async fn live_batches(
    ch: &pbrs_grpc::Channel,
    pair: &mut Option<LivePair>,
    messages: &[LiveData],
    depth: usize,
    samples: &mut Vec<u128>,
) {
    for batch in messages.chunks_exact(depth) {
        let start = std::time::Instant::now();
        if let Some((tx, rx)) = pair {
            for message in batch {
                tx.send(message.clone()).await.unwrap();
            }
            for expected in batch {
                let reply = rx.message().await.unwrap().expect("early EOF");
                assert_eq!(reply.name().as_bytes(), expected.name().as_bytes());
            }
        } else {
            // Same batch, but the queue is closed before the call is polled.
            let (tx, call) = ch.bidi::<LiveData, LiveData>(LIVE_PATH, pbrs_grpc::Request::new(()));
            for message in batch {
                tx.send(message.clone()).await.unwrap();
            }
            tx.close();
            let mut rx = call.await.unwrap().into_inner();
            for expected in batch {
                let reply = rx.message().await.unwrap().expect("early EOF");
                assert_eq!(reply.name().as_bytes(), expected.name().as_bytes());
            }
            assert!(rx.message().await.unwrap().is_none());
        }
        samples.push(start.elapsed().as_nanos());
    }
}

// A non-async boundary for Callgrind. Poll the whole current-thread runtime,
// including the upload pump and HTTP/2 connection, only inside this window.
#[inline(never)]
fn live_window(
    rt: &tokio::runtime::Runtime,
    ch: &pbrs_grpc::Channel,
    pair: &mut Option<LivePair>,
    messages: &[LiveData],
    depth: usize,
    samples: &mut Vec<u128>,
) {
    rt.block_on(live_batches(ch, pair, messages, depth, samples));
}

fn live_client(args: &[String]) {
    let addr: std::net::SocketAddr = args[2].parse().unwrap();
    let depth = match args[3].as_str() {
        "interactive" => 1,
        "bulk" | "closed" => 16,
        _ => panic!("expected interactive, bulk or closed"),
    };
    let n: usize = args[4].parse().unwrap();
    let width: usize = args[5].parse().unwrap();
    let warm: usize = args[6].parse().unwrap();
    assert!(n > 0 && warm > 0 && n % depth == 0 && warm % depth == 0);
    let messages: Vec<_> = (0..warm + n)
        .map(|i| {
            let name = format!("{i:0width$}");
            assert_eq!(name.len(), width);
            let mut msg = LiveData::new();
            msg.set_name(name);
            msg
        })
        .collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ch = rt.block_on(pbrs_grpc::Channel::connect(addr)).unwrap();
    assert!(ch.stream_buffer_size() >= depth);
    let mut samples = Vec::with_capacity(n.max(warm) / depth);
    let mut pair = rt.block_on(async {
        if args[3] == "closed" {
            return None;
        }
        let (tx, call) = ch.bidi::<LiveData, LiveData>(LIVE_PATH, pbrs_grpc::Request::new(()));
        tx.send(LiveData::new()).await.unwrap();
        let mut rx = call.await.unwrap().into_inner();
        assert!(rx.message().await.unwrap().unwrap().name().as_bytes().is_empty());
        Some((tx, rx))
    });
    rt.block_on(live_batches(&ch, &mut pair, &messages[..warm], depth, &mut samples));
    assert_eq!(samples.len() * depth, warm);
    samples.clear();
    count::start();
    let cpu = cpu_ns();
    let start = std::time::Instant::now();
    live_window(&rt, &ch, &mut pair, &messages[warm..], depth, &mut samples);
    let elapsed = start.elapsed().as_nanos();
    let cpu = cpu_ns() - cpu;
    let (alloc, bytes) = count::stop();
    assert_eq!(samples.len() * depth, n);
    if let Some((tx, mut rx)) = pair {
        tx.close();
        assert!(rt.block_on(rx.message()).unwrap().is_none());
    }
    samples.sort_unstable();
    let batches = samples.len();
    let p50 = samples[(batches - 1) / 2];
    let p99 = samples[(99 * batches).div_ceil(100) - 1];
    println!("{n} {depth} {batches} {p50} {p99} {elapsed} {cpu} {alloc} {bytes}");
}
