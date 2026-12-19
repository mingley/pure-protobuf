"""Bound the interpretation of lag spikes with a single idle spinning thread."""
import csv
import fcntl
import os
import random
import resource
import subprocess
import sys

from run import RATES, THROTTLED, due


def main(binary, cpus):
    assert len(cpus) == 2 and len(set(cpus)) == 2
    assert all(int(cpu) in os.sched_getaffinity(0) for cpu in cpus)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow("block,cpu,rate,offers,late,peak_ns,cpu_ms,involuntary,throttles".split(","))
    for block in range(6):
        cpu = cpus[block % 2]
        rates = list(RATES)
        random.Random(73013 + block).shuffle(rates)
        for rate in rates:
            with open(os.getenv("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock"), "a") as guard:
                fcntl.flock(guard, fcntl.LOCK_EX)
                count = THROTTLED()
                before = resource.getrusage(resource.RUSAGE_CHILDREN)
                raw = subprocess.check_output(["taskset", "-c", cpu, binary, str(rate)], timeout=15)
                after = resource.getrusage(resource.RUSAGE_CHILDREN)
                throttles = THROTTLED() - count
            offers, late, peak = map(int, raw.split())
            assert due(rate) == offers and 0 <= late <= offers
            cpu_ms = 1000 * (after.ru_utime - before.ru_utime + after.ru_stime - before.ru_stime)
            writer.writerow([block, cpu, rate, offers, late, peak, round(cpu_ms, 3),
                             after.ru_nivcsw - before.ru_nivcsw, throttles])
            sys.stdout.flush()


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
