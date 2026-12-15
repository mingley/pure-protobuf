"""Cross-check all 20 old cases, including nested messages and 256 fixed32 values."""
from capture import m

ARMS = dict(earlier=("earlier", "native"), current=("current", "native"), tree=("tree", "native"),
            peer=("peer", "peer"), in_current=("current", "peer"), in_tree=("tree", "peer"))


def capture():
    data = {"cost": {name: m.cost(pin, side, name) for name, (pin, side) in ARMS.items()},
            "sha256": m.hash_files([pin + "-" + binary for pin, _ in ARMS.values()
                                    for binary in ("clocked", "metered")] +
                                   ["mix.fds", "probe/src/main.rs", "probe/Cargo.lock"]),
            "trials": []}
    for one, four in (("4", "1-4"), ("3", "0-3")):
        trial = dict(cpus=[one, four], start=m.counters(), blocks=[])
        for step in range(4):
            arms = list(ARMS)
            arms = arms[step // 2:] + arms[:step // 2]
            order = [(1, one), (4, four)]
            direction = "forward"
            if step % 2:
                arms.reverse()
                order.reverse()
                direction = "reverse"
            block = {}
            for count, cpus in order:
                block[count] = {}
                for name in arms:
                    pin, side = ARMS[name]
                    lines = m.run("taskset", "-c", cpus, "./" + pin + "-clocked",
                                  "time", side, str(count), direction)
                    block[count][name] = {k: list(map(int, times)) for k, *times
                                          in map(str.split, lines.splitlines())}
            trial["blocks"].append(block)
            print("mixed", one, four, step, flush=True)
        trial["end"] = m.counters()
        data["trials"].append(trial)
    m.save("mixed.json.gz", data)


if __name__ == "__main__":
    capture()
