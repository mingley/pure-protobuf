import csv,collections,statistics as st,sys
rows=list(csv.DictReader(open(sys.argv[1]),delimiter='\t'))
groups=collections.defaultdict(lambda:collections.defaultdict(lambda:collections.defaultdict(list)))
for r in rows:
    groups[r['kind']+'/'+r['shape']][int(r['block'])][r['variant']].append(int(r['cpu_ns'])/int(r['N']))
for key,blocks in groups.items():
    if len(blocks)!=6:continue
    aa=[st.mean(blocks[b]['aa'])/st.mean(blocks[b]['before']) for b in (0,1)]
    ab=[st.mean(blocks[b]['after'])/st.mean(blocks[b]['before']) for b in range(2,6)]
    print(key, 'AA',*[round(x,3) for x in aa],'AB',*[round(x,3) for x in ab])
