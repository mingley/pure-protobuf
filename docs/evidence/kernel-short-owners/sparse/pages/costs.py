"""Compare the page layout model with the archived x86-64 heap traces."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from counters import counters


def schedules(primary, controls):
    # Only schedules that never fall back to ordinary slots. In varied1024
    # the three control indices (0, 342, 684) all hold a one-byte value.
    for case in ("unique1024", "labels16", "varied1024"):
        for mode, stride in (("two", 512), ("three", 342)):
            yield controls, case, mode, stride
    for case in ("unique1024", "pairs1024", "same1024", "cyclic1024",
                 "draw32", "split1024", "empty1024", "labels16"):
        for mode, stride in (("half", 2), ("all", 1)):
            yield primary, case, mode, stride


def input_bytes(case, index):
    # Borrowed nonempty bytes become a temporary ProtoBytes. Labels fit
    # the inline string and every eighth split value is empty.
    if case in {"empty1024", "labels16"} or (case == "split1024" and index % 8 == 7):
        return 0
    if case == "varied1024":
        return (index + 1) % 18
    return 8


def main(root):
    # counters checks agreement of calls, requested, live and peak between
    # glibc and jemalloc for every role and stage.
    primary = counters(root, 51)
    controls = counters(root / "controls", 15)
    print("# Page cost model\n")
    print("Changes are relative to a single edit of the same input. All byte "
          "counts use requested sizes. Peak covers both clone generations.\n")
    print("| Case | Edits | Pages | Modeled extra input calls | Predicted extra live bytes "
          "| Observed extra live bytes | Parse + edit calls | First clone calls | Peak bytes |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|")
    for data, case, mode, stride in schedules(primary, controls):
        writes = range(0, 1024, stride)
        pages = len({index // 32 for index in writes[2:]})
        page_calls = 2 + pages if pages else 0
        page_bytes = 40 + 16 * 32 + 640 * pages if pages else 0
        inputs = [input_bytes(case, index) for index in writes[1:]]
        extra_calls = sum(size > 0 for size in inputs)
        first = primary["glibc", case, "first", "compact", "edit"]
        key = ("glibc", case, mode, "compact")
        edited = data[*key, "edit"]
        clone = data[*key, "clone"][0] - edited[0]
        peak = data[*key, "drop"][4]
        observed = tuple(edited[i] - first[i] for i in range(3))
        expected = page_calls + extra_calls, page_bytes + sum(inputs), page_bytes
        assert observed == expected, (case, mode, observed, expected)
        print("| " + case, mode, pages, f"{extra_calls:,}", f"{page_bytes:,}", f"{observed[2]:,}",
              f"{edited[0]:,}", clone, f"{peak:,}", sep=" | ", end=" |\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
