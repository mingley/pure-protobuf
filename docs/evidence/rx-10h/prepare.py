"""Build a disposable instrumented copy, leaving the checkout and registry untouched."""
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tomllib

PIN = '5dda141618931513edd161b4017a2841d847e750'
HERE = Path(__file__).resolve().parent
SOURCES = 'Cargo.toml Cargo.lock README.md build.rs src vendor pbrs-grpc proto rpc-bench protobuf-tonic examples/greeter examples/axum-cohost examples/tonic-ports'.split()


def edit(path, old, new, count=1):
    text = path.read_text()
    if text.count(old) != count:
        raise ValueError(f"{path.name} expected {count} sites for {old!r}")
    path.write_text(text.replace(old, new))


def append(path, text):
    with path.open('a') as out:
        out.write('\n' + text + '\n')


def metadata(root, *options):
    return json.loads(subprocess.check_output(['cargo', 'metadata', '--format-version=1',
                      '--manifest-path', root/'rpc-bench/Cargo.toml', '--offline', *options]))


def registry(meta, root, name, version, checksum):
    # Use the actual unmodified, pinned crate archive for the comparison.
    pkg, = [p for p in meta['packages'] if p['name'] == name and p['version'] == version]
    source = Path(pkg['manifest_path']).parent
    archive = source.parents[2]/'cache'/source.parent.name/(source.name + '.crate')
    if hashlib.sha256(archive.read_bytes()).hexdigest() != checksum:
        raise ValueError(f'{name} checksum')
    with tarfile.open(archive) as source_tar:
        source_tar.extractall(root, filter='data')
    return root/source.name


def instrument(h2, native):
    recv = h2/'proto/streams/recv.rs'
    incoming = h2/'proto/streams/streams.rs'
    send = h2/'proto/streams/send.rs'
    encoder = h2/'codec/framed_write.rs'
    # Headers entering pending_accept and the end of the request body can
    # precede or follow the stream handoff. Keep the two timestamps distinct.
    if native:
        edit(recv, '                let cached_facts = frame.stock_facts();',
             '                let cached_facts = frame.stock_facts();\n                let rx_id = frame.stream_id();')
        edit(recv, 'self.pending_accept.push_resolved(stream, sp);',
             'rxmark::record(rx_id.into(), 0);\n                self.pending_accept.push_resolved(stream, sp);')
    mark = 'self.pending_accept.push(stream);'
    edit(recv, mark, 'rxmark::record(stream_id.into(), 0);\n                ' + mark)
    mark = 'let payload_len = frame.payload().len();' if native else 'let sz = frame.flow_controlled_len();'
    edit(recv, mark, 'if frame.is_end_stream() { rxmark::record(frame.stream_id().into(), 1); }\n        ' + mark)
    mark = '        let mut stream = me.store.resolve(key);' if native else 'let stream = &mut me.store.resolve(key);'
    edit(incoming, mark, mark + '\n        rxmark::incoming(stream.id.into());')
    # The native fast path queues a pre-boxed frame and bypasses generic buffering.
    mark = 'let end_stream = frame.is_end_stream();'
    parts = send.read_text()
    for symbol in (['send_headers', 'send_headers_boxed'] if native else ['send_headers']):
        start = parts.index('pub fn ' + symbol + '<')
        line = parts.index(mark, start)
        queue = parts.index('self.prioritize\n', line)
        parts = parts[:queue] + 'if !end_stream { rxmark::record(frame.stream_id().into(), 5); }\n        ' + parts[queue:]
    send.write_text(parts)
    mark = ('fn buffer_headers(&mut self, v: Box<frame::Headers>) -> Result<(), UserError> {'
            if native else 'Frame::Headers(v) => {')
    edit(encoder, mark, mark + '\n        if !v.is_end_stream() { rxmark::record(v.stream_id().into(), 6); }')


def dispatch(root, hyper):
    native = root/'pbrs-grpc/src/server/connection.rs'
    mark = 'let precomputed = crate::wire::headers::take_accept_facts();'
    edit(native, mark, 'let rx_id = rxmark::take();\n                ' + mark)
    edit(native, 'admitted.push(async move {',
         'rxmark::record(rx_id, 3);\n                admitted.push(async move {\n                    rxmark::record(rx_id, 4);')
    server = hyper/'src/proto/h2/server.rs'
    mark = 'Some(Ok((req, mut respond))) => {'
    edit(server, mark, mark + '\n                        let rx_id = rxmark::take();')
    edit(server, 'let fut = H2Stream::new(', 'let fut = H2Stream::new(rx_id,')
    edit(server, 'exec.execute_h2stream(fut);', 'rxmark::record(rx_id, 3);\n                        exec.execute_h2stream(fut);')
    edit(server, 'reply: SendResponse<SendBuf<B::Data>>,', 'rx_id: u32,\n        reply: SendResponse<SendBuf<B::Data>>,')
    edit(server, 'fn new(\n        fut: F,', 'fn new(\n        rx_id: u32,\n        fut: F,')
    edit(server, 'reply: respond,', 'rx_id,\n            reply: respond,')
    # A service may return Pending before the entire request arrives.
    edit(server, 'let res = match h.poll(cx) {', '''if *me.rx_id != 0 {
                        rxmark::record(std::mem::take(me.rx_id), 4);
                    }
                    let res = match h.poll(cx) {''')
    main = root/'rpc-bench/src/main.rs'
    edit(main, 'async fn main() {', '''async fn main() {
    if let Ok(count) = std::env::var("RX10_COUNT") {
        rxmark::start(count.parse().unwrap());
        let mut signal = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()).unwrap();
        drop(tokio::spawn(async move {
            signal.recv().await.unwrap();
            rxmark::snapshot();
        }));
    }''')


def setup(root):
    root.mkdir()
    tree = subprocess.check_output(['git', 'archive', PIN, *SOURCES])
    with tarfile.open(fileobj=io.BytesIO(tree)) as archive:
        archive.extractall(root, filter='data')
    bench = root/'rpc-bench/Cargo.toml'
    lock = tomllib.loads(bench.with_name('Cargo.lock').read_text())['package']
    meta = metadata(root, '--locked')
    copies = {}
    for name in ['h2', 'hyper']:
        item, = [x for x in lock if x['name'] == name]
        copies[name] = registry(meta, root, name, item['version'], item['checksum'])
    mark = root/'rxmark'
    mark.mkdir()
    (mark/'Cargo.toml').write_text('''[package]
name = "rxmark"
version = "0.0.0"
edition = "2024"
[lib]
path = "marks.rs"
[dependencies]
rustix = { version = "=1.1.5", features = ["time"] }
''')
    (mark/'marks.rs').write_bytes((HERE/'marks.rs').read_bytes())
    for manifest in [bench, root/'pbrs-grpc/Cargo.toml', *(c/'Cargo.toml' for c in copies.values())]:
        append(manifest, '[dependencies.rxmark]\npath = "../rxmark"')
    append(bench, '[patch.crates-io]\n' + '\n'.join(f'{name}.path = "../{c.name}"' for name, c in copies.items()))
    instrument(root/'pbrs-grpc/src/h2_backend', True)
    instrument(copies['h2']/'src', False)
    dispatch(root, copies['hyper'])
    after = metadata(root)
    def packages(doc):
        return {(p['name'], p['version']) for p in doc['packages']}
    if packages(meta) | {('rxmark', '0.0.0')} != packages(after):
        raise ValueError('package versions changed')
    for name, copy in copies.items():
        pkg, = [p for p in after['packages'] if p['name'] == name]
        if Path(pkg['manifest_path']) != copy/'Cargo.toml':
            raise ValueError(f'{name} patch not selected')


if __name__ == '__main__':
    setup(Path(sys.argv[1]).resolve())
