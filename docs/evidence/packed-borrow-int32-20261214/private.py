"""Additional controls for parsing, edits and the 32-byte cutoff on borrowed input."""
import borrow

suite = borrow.suite
suite.HERE = borrow.HERE / "private"
suite.cases.clear()
# The last ID changes from one byte to two. Counts 30, 31 and 32
# therefore exercise payloads of 31, 32 and 33 bytes respectively.
for size in (9, 15, 16, 17, 30, 31, 32, 33):
    suite.cases[f"lateparse{size}"] = 2048
    if size != 9:
        for op in ("first", "again"):
            suite.cases[f"late{op}{size}"] = 2048
for case in ("lateclone9", "lateedit9", "latecached9", "shortparse9"):
    suite.cases[case] = 2048
for size in (9, 23, 24):
    for op in ("parse", "forward", "again"):
        suite.cases[f"lastneg{op}{size}"] = 2048

if __name__ == "__main__":
    suite.main()
