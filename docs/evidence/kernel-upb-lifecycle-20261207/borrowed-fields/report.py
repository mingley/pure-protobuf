"""Summarize paired generated scalar and guard observations from capture.py."""
import csv
import sys
from pathlib import Path
from statistics import median

def cells(file):
    with file.open() as src:
        return list(csv.DictReader(src))

def ns(row):
    return int(row['cpu_ns'])/int(row['iterations'])

def emit(label, group, x, y):
    xx=[ns(a) for a in x]; yy=[ns(b) for b in y]
    assert len(xx)==len(yy)>0
    ratios=[a/b for a,b in zip(xx,yy)]
    h=len(ratios)//2
    print(f'{label:10} {group:20} {median(xx):7.2f} {median(yy):7.2f} '
          f'{median(ratios):.3f}x {median(ratios[:h]):.3f}/{median(ratios[h:]):.3f} '
          f'{sum(r>1 for r in ratios)}/{len(ratios)} {min(ratios):.3f}..{max(ratios):.3f}')

def main():
    for dest in map(Path,sys.argv[1:]):
        series=[]
        for file in sorted(dest.glob('[0-3]-*.csv')):
            process,arm=file.stem.split('-')
            for row in cells(file):
                series.append(row|{'process':int(process),'arm':arm})
        assert len(series)==384
        first=series[0]['arm']
        blocks=(0,1,3,2) if first=='stock' else (1,0,2,3)
        for shape in ('new_empty','new_scalars','parse_empty','parse_id','parse_ts','parse_full'):
            def select(arm,impl,index):
                return sorted((r for r in series if r['arm']==arm and r['implementation']==impl and
                               r['stage']==shape and r['process']==index),key=lambda r:int(r['pair']))
            a,b,c,d=blocks
            stock=select('stock','pbrs',a)+select('stock','pbrs',c)
            cand=select('candidate','pbrs',b)+select('candidate','pbrs',d)
            upb=select('candidate','upb',b)+select('candidate','upb',d)
            emit(dest.name,shape,stock,cand)
            if shape=='parse_full': emit(dest.name,'C upb/candidate',upb,cand)
        timed=cells(dest/'timings.csv')
        for shape in ('typed_scalars','wide_near','wide_oneof','sparse_high_tag','packed','child','map'):
            def selected(arm):
                return sorted((r for r in timed if r['shape']==shape and r['arm']==arm),key=lambda r:int(r['block']))
            x,y=selected('stock'),selected('candidate')
            assert len(x)==len(y)==12
            emit(dest.name,shape,x,y)
            if shape=='typed_scalars':
                cpp=selected('cpp')
                assert len({r['digest'] for r in x+y+cpp})==1
                emit(dest.name,'C++/candidate',cpp,y)
        for name in ('nr_throttled','throttled_usec'):
            def val(term):
                stats=dict(l.split() for l in (dest/f'cgroup-{term}.txt').read_text().splitlines())
                return int(stats[name])
            print(dest.name,name,val('after')-val('before'))
        print('equal counts', (dest/'stock-alloc.csv').read_bytes()==(dest/'candidate-alloc.csv').read_bytes())

if __name__=='__main__':
    main()
