"""Validate all three comparisons and the three separate client profiles offline."""
import json
from pathlib import Path
import runpy

from paired import check, replay

HERE = Path(__file__).resolve().parent
heap = runpy.run_path(str(HERE.parent / "cl-09g" / "replay.py"))


def profile(name, hashes):
    folder = HERE / name
    pins = {k: v for v, k in (s.split() for s in (folder / "inputs.sha256").read_text().splitlines())}
    key = "base" if name == "base" else "candidate"
    check(pins == {"client-pbrs": hashes[key], "server-go": hashes["server-go"],
                   "small.pb": hashes["small.pb"]}, f"wrong profile input for {name}")
    heap["validate_shapes"](folder / "shape.jsonl")
    print(name)
    for transport in ("h2c", "tls"):
        counts = heap["profile"](folder, transport, False)
        n = counts["frames"]
        check(counts["driver"] == n and counts["general_receive"] == (n if name == "base" else 2),
              "driver or general receive allocation count changed")
        actual = tuple(counts[k] for k in ("metadata_from_response", "metadata_from_trailers",
                                          "map_allocs", "map_bytes"))
        expected = {
            "base": (n, n, 4 * (n - 1), 376 * (n - 1)),
            "headers": (0, n, 2 * n, 240 * n - 104),
            "both": (0, 0, 4, 376),
        }
        check(actual == expected[name], f"unexpected archived counts in {name}/{transport}")


if __name__ == "__main__":
    common = None
    for role in ("headers", "both"):
        inputs = json.loads((HERE / role / "inputs.json").read_text())
        hashes = inputs["sha256"]
        check(hashes["server-go"] == heap["PINNED"]["server-go"], "wrong Go server")
        controls = {name: digest for name, digest in hashes.items() if name != "candidate"}
        if common is None:
            profile("base", hashes)
            common = controls, inputs["server_cpu"], inputs["client_cpu"]
        check(common == (controls, inputs["server_cpu"], inputs["client_cpu"]), "controls changed")
        print(role, "vs previous client")
        profile(role, hashes)
        replay(HERE / role)

    tonic = json.loads((HERE / "tonic/inputs.json").read_text())
    check(tonic["tonic"] and tonic["sha256"] == dict(hashes, base=hashes["candidate"]),
          "Tonic must run in the same executable as the updated driver")
    check((tonic["server_cpu"], tonic["client_cpu"]) == common[1:], "different CPU pair")
    print("updated client vs Tonic")
    replay(HERE / "tonic")
