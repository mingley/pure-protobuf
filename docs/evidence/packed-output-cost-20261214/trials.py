"""Compare the isolated map writer experiments with the unchanged generated caller."""
from stages import HERE
import report


def compare(folder, baseline):
    print(folder.name)
    _, candidate = report.work(folder)
    print("                         base     trial    Ir change")
    for case in report.CASES:
        changes = []
        for link in report.BUILDS:
            k = f"{link}/{case}/pbrs/rpc"
            old, new = baseline[k], candidate[k]
            if old[1:] != new[1:]:
                raise ValueError(f"allocation change at {k}")
            peer = f"{link}/{case}/prost/rpc"
            if baseline[peer] != candidate[peer]:
                raise ValueError(f"Prost control changed at {peer}")
            changes.append((old[0], new[0]))
        if len(set(changes)) != 1:
            raise ValueError(f"two links disagree on instruction counts for {case}")
        a, b = changes[0]
        print(f"{case:25}{a:4g}     {b:4g}    {100*(b/a-1):+6.2f}%")


if __name__ == "__main__":
    _, baseline = report.work(HERE)
    for patch in sorted((HERE / "trials").glob("*.patch")):
        compare(patch.with_suffix(""), baseline)
