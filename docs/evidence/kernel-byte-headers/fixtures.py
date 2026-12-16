from pathlib import Path
import sys
sys.path.insert(0, 'docs/evidence/kernel-packed')
from cases import varint
def block(field, n, size):
    return b"".join(varint(field*8+2)+varint(size)+bytes([65+i%26])*size for i in range(n))
def cases():
    for n in (1, 2, 3, 4, 5, 8, 9, 16, 31, 32, 64, 256, 1024):
        for size in (0, 8):
            yield f"b{n}-{size}", block(1,n,size)
    for n in (1, 8, 32):
        yield f"b{n}-512", block(1,n,512)
        yield f"s{n}-12", block(2,n,12)
        yield f"labels{n}", block(1,n,8)+block(2,n,12)
    yield "single", block(3,1,128)
    yield "empty", b''
if __name__=='__main__':
    out=Path(sys.argv[1])
    for name,wire in cases():
        (out/name).write_bytes(wire)
