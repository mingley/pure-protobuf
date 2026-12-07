"""A gzip member with a repeatable timestamp, or ordinary JSON for local replay."""
import gzip
import json

def put(path, obj):
    raw = (json.dumps(obj, separators=(',', ':')) + '\n').encode()
    path.write_bytes(gzip.compress(raw, mtime=0) if path.suffix == '.gz' else raw)

def get(path):
    raw = path.read_bytes()
    return json.loads(gzip.decompress(raw) if path.suffix == '.gz' else raw)
