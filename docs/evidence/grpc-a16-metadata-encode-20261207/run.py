import csv, subprocess, sys
from pathlib import Path
def measure(version,kind,shape,n):
    return [int(x) for x in subprocess.check_output(['./'+version,kind,shape,str(n)]).split()]
CASES=[('server','empty',140000),('client','empty',60000),('trailer','empty',80000),
       ('server','present',100000),('server','ascii',80000),('client','ascii',60000),
       ('client','four',40000),('trailer','four',40000),('server','sixteen',20000),('server','binary',10000)]
with open('heap.tsv','w') as file:
    wr=csv.writer(file,delimiter='\t');wr.writerow(('kind','shape','variant','N','alloc_calls','requested_bytes'))
    for kind,shape,_ in CASES:
        for var in ('before','after'):
            small,large=(measure(var+'-meter',kind,shape,n) for n in (256,512))
            assert large==[2*x for x in small]
            for n,count in [(256,small),(512,large)]:wr.writerow([kind,shape,var,n,*count])
with open(sys.argv[1],'w') as file:
    wr=csv.writer(file,delimiter='\t')
    wr.writerow(('block','order','kind','shape','variant','N','cpu_ns','wall_ns'))
    for block in range(6):
        order=['before','aa','aa','before'] if block<2 else ['before','after','after','before']
        if block%2:order.reverse();order=order[2:]+order[:2]
        for kind,shape,n in (CASES if block%2==0 else reversed(CASES)):
            for pos,var in enumerate(order):
                wr.writerow((block,pos,kind,shape,var,n,*measure(var,kind,shape,n)))
                file.flush()
