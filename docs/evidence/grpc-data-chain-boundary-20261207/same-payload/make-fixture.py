"""Reconstruct the narrow native endpoint sources in a disposable source tree."""
import argparse
from pathlib import Path
import subprocess

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--source', required=True, type=Path, help='Pristine disposable dea4c06 source tree')
p.add_argument('--generated', required=True, type=Path, help='rpc-bench build script OUT_DIR')
args=p.parse_args()
root=args.source
gen=args.generated
lib=root/'pbrs-grpc/src/lib.rs'
assert 'const LOAD_MAX_PAYLOAD_BYTES:' not in lib.read_text()
subprocess.run(['git','apply','--check',str(Path(__file__).resolve().with_name('route.patch'))],cwd=root,check=True)
subprocess.run(['git','apply',str(Path(__file__).resolve().with_name('route.patch'))],cwd=root,check=True)
bench=root/'rpc-bench/src'
src=root/'pbrs-grpc/src'
lib=src/'lib.rs'
main=(bench/'main.rs').read_text()
service=(bench/'native_prost.rs').read_text()
msgs=(gen/'grpc.testing.rs').read_text().split('/// Generated client implementations.')[0]
assert 'pub mod test_service_client' not in msgs
(src/'probe_messages.rs').write_text(msgs)
(src/'probe_gen.rs').write_text((gen/'grpc/testing/test.pbrs_grpc.rs').read_text())
(src/'payload.rs').write_text((bench/'payload.rs').read_text())
read_body=main[main.index('fn prost_payload_body('):].split('\n}')[0]+'\n}'
reply=main[main.index('async fn prost_stream_reply('):main.index('#[tonic::async_trait]',main.index('async fn prost_stream_reply('))]
handler=service[service.index('    async fn streaming_output_call('):service.index('    async fn streaming_input_call(')]
with lib.open('a') as out:
 out.write('''
const LOAD_MAX_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;
mod payload;
mod prost_gen { include!("probe_messages.rs"); }
mod native_prost_gen { pub use crate::prost_gen::*; include!("probe_gen.rs"); }
use std::time::Duration;
'''+read_body+'\n'+reply+'''
mod probe_handler {
use super::{native_prost_gen, payload, prost_gen, prost_payload_body, Request, Status, Response, Duration};
use crate::codec::prost::Streaming;
pub struct Interop { pub response_channel_depth: usize, pub reply_gap: Duration }
impl native_prost_gen::TestService for Interop {
'''+handler+''' }
}
#[tokio::main(flavor = "multi_thread", worker_threads=2)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let size: usize = args[1].parse().unwrap();
    let gap = Duration::from_millis(args[2].parse().unwrap());
    payload::configure(payload::Pattern::Noise, 7, 1024, size).unwrap();
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr=listener.local_addr().unwrap();
    println!("READY addr={addr} transport=native response_channel_depth=8 payload_validation=full-body payload_response_bytes={size}");
    let service=probe_handler::Interop{response_channel_depth:8, reply_gap:gap};
    Server::new(native_prost_gen::TestServiceServer::new(service)).into_router().config(ServerConfig::default().max_send_buffer_size(400*1024).gzip_compression_level(6).send_compressed(false)).serve_listener(listener).await.unwrap();
}
''')
