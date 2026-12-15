"""Keep rejected reads and mismatched returns out of the timing comparison."""
from copy import deepcopy
import unittest

import results as r


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.first, cls.repeat = (r.shared["load"](r.HERE / (s + ".json.gz"))
                                 for s in ("data", "repeat"))

    def test_clean_rebuild(self):
        self.assertEqual(self.first["inputs"], self.repeat["inputs"])
        self.assertEqual(r.check(self.first), r.check(self.repeat))
        for t in self.first["trials"] + self.repeat["trials"]:
            before, after = t["reads"]["before"], t["reads"]["after"]
            self.assertEqual([before[k][1] - after[k][1] for k in ("zero", "one", "many")],
                             [0, 2, 32])
            self.assertEqual(after["many"][1:], [56, 3165])
            self.assertEqual(after["parse.many"][1:], [54, 2437])
            self.assertEqual(t["lookup"]["after"]["missing-name"][-2:], [0, 0])

    def test_invalid_pairs(self):
        for key in ("reject-one", "upper-ignore", "FieldNameDuplicate", "conflict"):
            data = deepcopy(self.first)
            reads = data["trials"][0]["reads"]["peer"]
            reads[key] = reads["json"]
            with self.assertRaises(AssertionError):
                r.check(data)

    def test_wrong_field_value(self):
        data = deepcopy(self.first)
        data["outcomes"]["after"]["child"] = "empty"
        with self.assertRaises(AssertionError):
            r.check(data)

    def test_incomplete_timing(self):
        data = deepcopy(self.first)
        del data["trials"][1]["blocks"][1]["lookup"]["before"]["alias"]
        with self.assertRaises(AssertionError):
            r.check(data)


if __name__ == "__main__":
    unittest.main()
