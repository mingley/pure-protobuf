"""Repeat the target writes and their adjacent controls in longer batches."""
import sys

import suffix
import recheck

cases = (
    "sharelatefirst8", "sharelatefirst9", "sharelatefirst10", "sharelatefirst14",
    "sharelateforward8", "sharelateforward9", "sharelateforward10",
    "sharelatefullfirst9", "sharelatefullforward9", "shareshortfirst9",
    "sharelastnegfirst9", "sharelastnegreadedit18", "sharenegativefullfirst16",
    "sharerearreadedit26",
)
recheck.CASES = {case: 2 * suffix.suite.cases[case] for case in cases}
recheck.KEYS = [case + "/pbrs/rpc" for case in cases]
recheck.BINS = dict(old="./old/field.time", new="./new/field.time",
                    old2="./old/mirror", new2="./new/mirror")
recheck.ROUNDS = 24

if __name__ == "__main__":
    if sys.argv[1:] == ["--alternative"]:
        folder = suffix.HERE / "held/alternative"
        recheck.replay(recheck.load(folder / "followup.json.gz"), folder)
    elif len(sys.argv) > 1:
        recheck.main()
    else:
        data = recheck.load(suffix.HERE / "followup.json.gz")
        if data["sha256"] != recheck.load(suffix.HERE / "recheck.json.gz")["sha256"]:
            raise ValueError("follow-up binaries differ from the original repeat")
        recheck.replay(data, suffix.HERE)
