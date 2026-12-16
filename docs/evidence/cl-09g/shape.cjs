// Probe grpc-go independently of the generated Rust client.
const http2 = require("node:http2");
const fs = require("node:fs");
const assert = require("node:assert/strict");
const [url, input, ca] = process.argv.slice(2);
const data = fs.readFileSync(input);
assert.equal(data.length, 54);
const frame = Buffer.concat([Buffer.from([0, 0, 0, 0, data.length]), data]);
const client = http2.connect(url, ca ? {ca: fs.readFileSync(ca), servername: "localhost"} : {});

async function unary() {
    const request = client.request({
        ":method": "POST",
        ":path": "/bench.Bench/Unary",
        "content-type": "application/grpc",
        "te": "trailers",
        "grpc-accept-encoding": "identity,gzip,deflate",
        "user-agent": "pbrs-grpc/0.1.3",
    });
    let head, tail;
    request.on("response", headers => { head = headers; });
    request.on("trailers", headers => { tail = headers; });
    request.end(frame);
    const received = [];
    for await (const chunk of request) received.push(chunk);
    assert.deepEqual(Buffer.concat(received), frame);
    assert.equal(head[":status"], 200);
    assert.equal(tail["grpc-status"], "0");
    console.log(JSON.stringify({url, head, tail, verified_bytes: data.length}));
}

async function main() {
    try {
        for (let i = 0; i < 3; i++) await unary();
    } finally {
        client.close();
    }
}

main().catch(error => {
    console.error(error);
    process.exitCode = 1;
});
