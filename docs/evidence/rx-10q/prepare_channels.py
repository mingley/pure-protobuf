"""Extend the disposable RX-10o server observer, never the registry or working tree."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/rx-10o")
import prepare_pair as prior


def handlers(root):
    # Only the unary-request, streaming-response Prost fixture on each stack.
    # Carry the HTTP/2 ID through channel creation, not a worker or task ID.
    for name, create, value in [
        ("native_prost", "let (tx, stream) = Streaming::channel", "response"),
        ("main", "let (tx, rx) = tokio::sync::mpsc::channel", "Ok(msg)"),
    ]:
        path = root / "rpc-bench/src" / (name + ".rs")
        text = path.read_text()
        first = text.index("\n    async fn streaming_output_call(")
        last = text.index("\n    async fn streaming_input_call(", first)
        body = text[first:last]
        create += "(self.response_channel_depth);"
        send = f"""if tx.send({value}).await.is_err() {{
                    break;
                }}"""
        if body.count(create) != 1 or body.count(send) != 1:
            raise ValueError("response channel or send site changed")
        body = body.replace(create, f"""rxmark::arm_reply(rx_id);
        {create}
        rxmark::assert_bound();""")
        body = body.replace(send, f"""if index == 0 {{ rxmark::record(rx_id, 35); }}
                {send}
                if index == 0 {{ rxmark::record(rx_id, 36); }}""")
        path.write_text(text[:first] + body + text[last:])


def instrument(root):
    edit, append = prior.edit, prior.append
    marks = root / "rxmark/marks.rs"
    edit(marks, "const N: usize = 35;", "const N: usize = 39;")
    append(marks, """
// RX-10q. No task switches or await points in the armed section. Only
// channel construction takes this ID. A moved receiver keeps its own ID.
thread_local! {
    static REPLY: Cell<u32> = const { Cell::new(0) };
}
pub fn arm_reply(id: u32) {
    assert_eq!(current_rpc(), id);
    assert_eq!(REPLY.replace(id), 0);
}
pub fn bind_reply() -> u32 { REPLY.take() }
pub fn assert_bound() { assert_eq!(REPLY.get(), 0); }

// The connections serialize DATA submissions under the streams lock.
// The first positive-length frame can cover more than one gRPC message.
pub fn submit_data(id: u32) {
    let Some(fields) = row(id) else { return };
    if fields[38].load(Relaxed) == 0 {
        record(id, 38);
    }
}
""")
    handlers(root)
    chan, = root.glob("tokio-*/src/sync/mpsc/chan.rs")
    edit(chan, "struct RxFields<T> {", "struct RxFields<T> {\n    reply_id: u32,")
    edit(chan, "rx_fields: UnsafeCell::new(RxFields {", """rx_fields: UnsafeCell::new(RxFields {
            reply_id: rxmark::bind_reply(),""")
    # Receiver-exclusive fields. Timestamp the first pop, before releasing
    # capacity or draining further items in recv_many.
    for mark, count in [("Some(Read::Value(value)) => {", 2), ("TryPopResult::Ok(value) => {", 1)]:
        edit(chan, mark, mark + """
                            if rx_fields.reply_id != 0 {
                                rxmark::record(std::mem::take(&mut rx_fields.reply_id), 37);
                            }""", count)
    h2, = root.glob("h2-*/src/proto/streams/send.rs")
    for path, frame, suffix in [
        (h2, "&frame", ""),
        (root / "pbrs-grpc/src/h2_backend/proto/streams/send.rs", "frame.as_ref().unwrap()", "sp, "),
    ]:
        mark = f"""self.prioritize
            .send_data(frame, buffer, stream, {suffix}counts, task)"""
        edit(path, mark, f"""let probe = {frame};
        if probe.payload().has_remaining() {{
            rxmark::submit_data(probe.stream_id().into());
        }}
        {mark}""")


if __name__ == "__main__":
    tree = Path(sys.argv[1]).resolve()
    if prior.PIN != "525860a3da24bd3d6e6dfd247827aec976c593e3":
        raise ValueError("wrong RX-10o source pin")
    prior.setup(tree)
    instrument(tree)
