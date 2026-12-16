"""Trace each service poll through header submission in an RX-10h private build."""
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
import argparse

PIN = '8f86430a5cf58a25b4b008b655ee3b75e8a60ff2'
HERE = Path(__file__).resolve().parent


def instrument_polls(root, edit, append):
    native = root/'pbrs-grpc/src/server/connection.rs'
    # Wrap each RPC, not the parent connection poll (which can drive many).
    # Project in place, with no extra task, box or async forwarding layer.
    edit(native, '''admitted.push(async move {
                    rxmark::record(rx_id, 4);''',
         'admitted.push(PolledRpc { id: rx_id, rpc: async move {')
    tail = 'super::deadline::serve::<R, _>(dispatch, rpc).await;'
    edit(native, tail + '\n                });', tail + '\n                }});')
    append(native, '''
pin_project_lite::pin_project! {
    struct PolledRpc<F> {
        id: u32,
        #[pin]
        rpc: F,
    }
}
impl<F: Future> Future for PolledRpc<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let me = self.project();
        let _probe = rxmark::enter(*me.id);
        me.rpc.poll(cx)
    }
}
''')
    hyper, = root.glob('hyper-*/src/proto/h2/server.rs')
    # Keep the guard through Hyper's conversion of a Ready service result
    # into response headers. A Pending service returns through the same guard.
    edit(hyper, '''if *me.rx_id != 0 {
                        rxmark::record(std::mem::take(me.rx_id), 4);
                    }''', 'let _probe = rxmark::enter(*me.rx_id);')


def instrument_handlers(root, edit):
    # Both production-shaped Prost handlers spawn the same size sequence.
    # Capture the stream ID here; the producer can start on another worker
    # before spawn returns or after the headers have already been submitted.
    for name in ('native_prost.rs', 'main.rs'):
        path = root/'rpc-bench/src'/name
        text = path.read_text()
        start = text.index('\n    async fn streaming_output_call(')
        end = text.index('\n    async fn streaming_input_call(', start)
        before = text[start:end]
        after = before
        for site, replacement in [
            ('        payload::validate_request(',
             '        let rx_id = rxmark::current_rpc();\n'
             '        rxmark::record(rx_id, 10);\n        payload::validate_request('),
            ('        tokio::spawn(async move {',
             '        rxmark::record(rx_id, 11);\n'
             '        let rx_producer = tokio::spawn(async move {\n'
             '            rxmark::record(rx_id, 13);'),
            ('\n        });\n        Ok(',
             '\n        });\n        rxmark::record(rx_id, 12);\n'
             '        drop(rx_producer);\n        Ok('),
        ]:
            if after.count(site) != 1:
                raise ValueError(f'{name}: unexpected streaming handler for {site!r}')
            after = after.replace(site, replacement)
        edit(path, before, after)


def instrument_budget(root, edit, append):
    # Only the second, native-only run samples Tokio's cooperative budget.
    # Observe the handler race without wrapping it or changing its priorities.
    marks = root/'rxmark/marks.rs'
    edit(marks, 'const N: usize = 14;', 'const N: usize = 17;')
    append(marks, '''
pub fn before_select(remaining: bool) {
    let Some(fields) = row(current_rpc()) else { return };
    assert_eq!(fields[14].load(Relaxed), 0);
    fields[14].store(fields[POLLS].load(Relaxed), Relaxed);
    fields[15].store(u64::from(remaining), Relaxed);
}
''')
    mark = 'fields[stage].store(time, Release);'
    edit(marks, mark, mark + '''
    if stage == 10 {
        fields[16].store(fields[POLLS].load(Relaxed), Relaxed);
    }''')
    mark = '    tokio::pin!(handler);\n    tokio::select! {'
    edit(root/'pbrs-grpc/src/server/drain.rs', mark, '''    tokio::pin!(handler);
    rxmark::before_select(tokio::task::coop::has_budget_remaining());
    tokio::select! {''')


def setup(root, budget):
    # Use RX-10h's extraction, checksum checks, transport markers and
    # dependency validation, with this probe's source revision and recorder.
    spec = spec_from_file_location('rx10h', 'docs/evidence/rx-10h/prepare.py')
    build = module_from_spec(spec)
    spec.loader.exec_module(build)
    build.PIN, build.HERE = PIN, HERE
    build.setup(root)
    instrument_polls(root, build.edit, build.append)
    instrument_handlers(root, build.edit)
    if budget:
        instrument_budget(root, build.edit, build.append)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('--budget', action='store_true')
    args = parser.parse_args()
    setup(args.source.resolve(), args.budget)
