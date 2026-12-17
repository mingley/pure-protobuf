# Were earlier offers still waiting?

**In more than 91% of late admissions, the sender was on time and the
receiver had already recorded every earlier accepted offer before due.**
In those cases the handoff alone exceeded the historical 16.6236 µs
budget. At least 2,999 offers in **each** of the 21 windows still met
that description when requiring a 200 µs gap since the last admission.
Changing queue capacity alone has little support from these measurements.

The longest delays followed a different pattern. Of the 1,347 admissions
at least one 250 µs tick late in the [phase run](../phase/README.md), 1,212
had a late submission or an earlier receipt still outstanding at due.
In the [first run](../README.md), that count was 1,960 of 2,115.

| Measured offers | [First run](../raw.json.gz) | [Phase run](../phase/raw.jsonl.gz) |
| --- | ---: | ---: |
| Rejected | 45 | 0 |
| Admitted on time | 22,651 | 47,695 |
| Late submission | 2,336 | 3,719 |
| Earlier receipt outstanding | 1,468 | 660 |
| Handoff over budget | 62,887 | 66,184 |
| Combined delay | 613 | 1,742 |
| Total | 90,000 | 120,000 |

The [replay](lag.py) assigns each offer to the first matching row.
The last four categories cover only late admissions. A receipt timestamp
at the due time counts as outstanding. Rejections do not reset the
last arrival, which can come from warmup. Handoff runs from just before
the send attempt to the receiver timestamp after the blocking read.
Combined delays missed the limit even though both parts fit individually.
The 200 µs check uses four fifths of a tick as an exploratory filter.
It retains 60,794 and 64,129 of the over-budget handoffs respectively.

**Next check.** On isolated cores, timestamp the end of the send and
the start of each receive alongside both existing timestamps. Keep
the uninstrumented control, both datagram runs, the 64-slot queue
and interleaved start offsets. The current records cannot tell whether
a thread was parked or how much time was spent in the send itself.
These shared-host runs contain no RPCs.

From the repository root with Python 3.11 or newer, replay both captures
through their original checks, then verify the classification.

```bash
d=docs/evidence/cl-09p/lag
python3 -B "$d/lag.py"
python3 -B "$d/test_lag.py"
```
