"""Recompute the eight-request client streaming comparisons from checked samples."""
from csv import DictReader
from pathlib import Path
from statistics import median


def compare(rows):
    n, b, t = "native", "before", "tonic"
    for label, new, ref in [
        ("Server with previous client", (b, n), (b, b)),
        ("Client with previous server", (n, b), (b, b)),
        ("Server with Tonic client", (t, n), (t, b)),
        ("Client with Tonic server", (n, t), (b, t)),
        ("Pair vs previous", (n, n), (b, b)),
        ("Pair vs Tonic", (n, n), (t, t)),
    ]:
        pairs = [(r[new], r[ref]) for r in rows]
        rates = [float(x["rpc_s"]) / float(y["rpc_s"]) for x, y in pairs]
        columns = [label, f"{median(rates):.3f}×", f"{sum(v > 1 for v in rates)}/{len(rows)}"]
        for key in ("client_cpu_s", "server_cpu_s", "p99_ns"):
            delta = median(float(x[key]) / float(y[key]) for x, y in pairs) - 1
            columns.append(f"{delta:+.1%}".replace("-", "−"))
        print("| " + " | ".join(columns) + " |")


def client_costs(samples, codec, calls, rows):
    fields = ("user_us", "system_us", "voluntary", "involuntary")
    selected = {}
    for r in samples:
        if r["codec"] == codec and int(r["calls"]) == calls:
            i, pair = int(r["repeat"]), (r["client"], r["server"])
            assert rows[i][pair]["rpc_s"] == r["rpc_s"]
            assert (i, pair) not in selected and all(int(r[k]) >= 0 for k in fields)
            selected[i, pair] = r
    assert len(selected) == 9 * len(rows)
    print("\nClient resource medians per measured call, including warmup.\n")
    print("| Client | Server | User µs | System µs | Voluntary switches | Involuntary switches |")
    print("| --- | --- | ---: | ---: | ---: | ---: |")
    for client, server in sorted(rows[0]):
        group = [selected[i, (client, server)] for i in range(len(rows))]
        cells = [client, server, *(f"{median(int(r[k]) for r in group) / calls:.3f}" for k in fields)]
        print("| " + " | ".join(cells) + " |")


def report(root):
    with (root / "client-usage.csv").open() as stream:
        samples = list(DictReader(stream))
    assert len(samples) == 252
    print("# Eight requests per upload\n")
    print("Each row changes the indicated endpoint from previous to current except the last, "
          "which compares the current native pair with Tonic. All comparisons use matched blocks. "
          "Wins count higher RPC/s. Positive changes in process CPU or call p99 are worse. "
          "CPU includes warmup. See the [method](README.md#longer-upload-runs).")
    print("\n[Client counters](client-usage.csv) use getrusage on child exit. "
          "In the tables, native is 9561e101 and before is eb064ec5. "
          "The paired CPU columns above each counter table use process clock ticks.")
    for codec in ("prost", "pbrs"):
        for prefix, blocks, calls, warmup in (("", 6, 16384, 8), ("uploads-", 8, 65536, 64)):
            path = root / f"{prefix}{codec}.csv"
            rows = [{} for _ in range(blocks)]
            with path.open() as stream:
                for r in DictReader(stream):
                    if not prefix and (r["shape"], r["stream_messages"]) != ("client_stream", "8"):
                        continue
                    assert (r["shape"], r["stream_messages"]) == ("client_stream", "8")
                    assert (int(r["calls"]), int(r["warmup_rpcs"])) == (calls, warmup)
                    pair = r["client"], r["server"]
                    block = rows[int(r["repeat"])]
                    assert pair not in block
                    block[pair] = r
            assert all(len(r) == 9 for r in rows)
            print(f"\n## {codec} · {calls:,} calls\n")
            print(f"[Samples]({path.name}) · {blocks} blocks · {warmup} warmup calls\n")
            print("| Comparison | RPC/s | Wins | Client CPU | Server CPU | Call p99 |")
            print("| --- | ---: | ---: | ---: | ---: | ---: |")
            compare(rows)
            client_costs(samples, codec, calls, rows)


if __name__ == "__main__":
    report(Path(__file__).resolve().parent)
