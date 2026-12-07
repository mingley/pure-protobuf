"""Capture two frozen Rust builds and Google C/upb/C++ peers on Linux."""
import argparse
import csv
from pathlib import Path
import os
import subprocess

stages = ('new_empty', 'new_scalars', 'parse_empty','parse_id','parse_ts','parse_full')
shapes = ('wide_near','wide_oneof','sparse_high_tag','packed','child','map')
arms = ('stock','candidate')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', type=Path, required=True)
    parser.add_argument('--cpp-libs', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--cpu', type=int, required=True)
    parser.add_argument('--repeat', action='store_true')
    args = parser.parse_args()
    args.output.mkdir()
    os.sched_setaffinity(0,{args.cpu})
    env = os.environ | {'LD_LIBRARY_PATH':args.cpp_libs}

    def run(arm, kind, *parameters):
        return subprocess.check_output([args.bin_dir / f'{arm}-{kind}', *parameters],text=True,env=env)

    for arm in arms:
        run(arm,'stage','verify')
        run(arm,'cpp','verify')
        run(arm,'wide')
        (args.output / f'{arm}-alloc.csv').write_text(run(arm,'meter'))
    stats = Path('/sys/fs/cgroup/cpu.stat')
    (args.output/'cgroup-before.txt').write_text(stats.read_text())
    first, second = reversed(arms) if args.repeat else arms
    processes=[first,second,second,first]
    for process, arm in enumerate(processes):
        (args.output/f'{process}-{arm}.csv').write_text(run(arm,'stage'))
    with (args.output/'timings.csv').open('w',newline='') as file:
        writer=csv.writer(file,lineterminator='\n')
        writer.writerow(['block','position','shape','order','arm','iterations','cpu_ns','wall_ns','digest'])
        fixtures=('typed_scalars',*shapes)
        for block in range(12):
            for position in range(len(fixtures)):
                index=(position+block)%len(fixtures)
                shape=fixtures[index]
                if shape=='typed_scalars':
                    subjects=['stock','candidate','cpp']
                    shift=block%3
                    subjects=subjects[shift:]+subjects[:shift]
                    if (block//3 + int(args.repeat))%2: subjects.reverse()
                    for order, arm in enumerate(subjects):
                        values=run('stock' if arm=='cpp' else arm,'cpp','cpp' if arm=='cpp' else 'pbrs').strip().split(',')
                        assert len(values)==4 and int(values[0])==600000 and int(values[1])>0
                        writer.writerow([block,position,shape,order,arm,*values])
                else:
                    subjects=[first,second] if (block+index)%2==0 else [second,first]
                    for order,arm in enumerate(subjects):
                        values=run(arm,'wide',shape).strip().split(',')
                        assert len(values)==2 and int(values[0]) == 80000 and int(values[1])>0
                        writer.writerow([block,position,shape,order,arm,*values,'',''])
    (args.output/'cgroup-after.txt').write_text(stats.read_text())

if __name__=='__main__':
    main()
