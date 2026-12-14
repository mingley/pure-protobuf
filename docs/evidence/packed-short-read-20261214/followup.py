"""Repeat the slower mixed cases with longer batches and both pbrs links."""
import sys

import short
import recheck

cases = (
    "sharerearreadedit24", "sharerearreadedit25", "sharerearreadedit26",
    "sharenegativefullfirst16", "sharewidefirst5", "sharelatefirst9",
    "shareshortfirst9", "shareshortread9", "shareshortforward9",
    "sharefullforward16",
)
recheck.CASES = {key: 2 * short.suite.cases[key] for key in cases}
recheck.KEYS = [key + "/pbrs/rpc" for key in cases]
recheck.BINS = dict(old="./old/field.time", new="./new/field.time",
                    old2="./old/mirror", new2="./new/mirror")
recheck.ROUNDS = 24

if __name__ == "__main__":
    if sys.argv[1:] == ["--alternate"]:
        folder = short.HERE / "alternate"
        recheck.replay(recheck.load(folder / "followup.json.gz"), folder)
    elif len(sys.argv) > 1:
        recheck.main()
    else:
        data = recheck.load(short.HERE / "followup.json.gz")
        if data["sha256"] != recheck.load(short.HERE / "recheck.json.gz")["sha256"]:
            raise ValueError("follow-up binaries differ from the original repeat")
        recheck.replay(data, short.HERE)
