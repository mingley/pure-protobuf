"""Differential fuzzing of pbrs against Google's Python (upb) runtime.

Speaks the conformance protocol to target/release/conformance, once for the
generated types and once with --dynamic for reflective messages. Any change in
accept/reject or in the parsed value is reported with a reproducing input.

    cargo build --release --bin conformance
    pip install protobuf
    python3 fuzz/differential.py --seconds 60 --seed 1
"""

import argparse
import collections
import glob
import json
import math
import os
import random
import struct
import subprocess
import time

from google.protobuf import descriptor_pb2, descriptor_pool, json_format
from google.protobuf import message_factory, text_format

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TYPES = [
    "protobuf_test_messages.proto3.TestAllTypesProto3",
    "protobuf_test_messages.proto2.TestAllTypesProto2",
    "protobuf_test_messages.editions.TestAllTypesEdition2023",
]
INVALID_UTF8 = [b"\xff", b"\xed\xa0\x80", b"\xc0\x80", b"\xf4\x90\x80\x80", b"z" * 40 + b"\x80"]
WKT = ["Timestamp", "Duration", "FieldMask", "Struct", "Value", "ListValue", "Any",
       "Int32Value", "UInt64Value", "DoubleValue", "BytesValue", "StringValue"]


def load_pool(path):
    files = descriptor_pb2.FileDescriptorSet()
    with open(path, "rb") as f:
        files.ParseFromString(f.read())
    pool = descriptor_pool.DescriptorPool()
    for file in files.file:
        if file.edition != descriptor_pb2.EDITION_UNSTABLE:
            pool.Add(file)
    return pool


def varint(n):
    n &= (1 << 64) - 1
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def field(number, value):
    if isinstance(value, int):
        return varint(number << 3) + varint(value)
    return varint(number << 3 | 2) + varint(len(value)) + value


class Peer:
    def __init__(self, binary, *args):
        self.proc = subprocess.Popen([binary, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def run(self, name, kind, payload, output, ignore=False):
        request = (field({"wire": 1, "json": 2, "text": 8}[kind], payload)
                   + field(3, {"wire": 1, "json": 2, "text": 4}[output])
                   + field(4, name.encode()) + field(5, 3 if ignore else 1))
        self.proc.stdin.write(struct.pack("<I", len(request)) + request)
        self.proc.stdin.flush()
        head = self.proc.stdout.read(4)
        if len(head) < 4:
            raise RuntimeError(f"peer died: {self.proc.wait()}")
        body = self.proc.stdout.read(struct.unpack("<I", head)[0])
        pos = shift = size = 0
        tag = body[0] >> 3
        pos = 1
        while True:
            size |= (body[pos] & 127) << shift
            shift += 7
            pos += 1
            if body[pos - 1] < 128:
                break
        return tag, body[pos:pos + size]


# Inputs on which only the Python runtime differs from the C++ and Java ones
# are left out, such as quoted enum numbers and the largest float.
INTS = [0, 1, -1, 5, 127, 128, 2**31 - 1, 2**31, -2**31, -2**31 - 1, 2**32 - 1, 2**32,
        2**53, 2**53 + 1, 2**63 - 1, 2**63, -2**63, -2**63 - 1, 2**64 - 1, 2**64]
FLOATS = [0.0, -0.0, 0.1, 1.5, 1e-45, 1e-46, 3.4028236e38, 1e39, 5e-324,
          1.7976931348623157e308, 1e21, 1e-7, 123456789.125, 16777217.0, 0.30000001192092896]
STRINGS = ["", "a", "é", "\u2028", "\U0001f600", "a\"b\\c", "\x00", "\x1f\x7f", "</script>", "\ufeff",
           "\ud7ff\ue000", "x" * 30, "1", "true", "foo_bar", "\u0301"]
NUMBER_TEXT = ["1", "-1", "1.0", "1.5", "1e2", "1E+2", "1e-1", "100e-2", "01", "+1", "-0", "-0.0", "0x10", "010",
               "1.", ".5", "1e", "--1", "- 1", "1e400", "-1e400", "NaN", "nan", "Infinity", "-Infinity",
               "inf", "-inf", "infinity", "1f", "1.5F", " 1", "1 ", "", "2147483647.0", "2147483648",
               "4294967295", "4294967296", "-2147483648.0", "9223372036854775807", "9223372036854775808",
               "18446744073709551615", "18446744073709551616", "9007199254740993", "3.5e38", "1e10000000000"]
TIMES = ["2020-02-29T00:00:00Z", "2019-02-29T00:00:00Z", "0001-01-01T00:00:00Z", "0000-01-01T00:00:00Z",
         "9999-12-31T23:59:59.999999999Z", "9999-12-31T23:59:59-01:00", "1970-01-01T00:00:00.1Z",
         "1970-01-01T00:00:00.Z", "1970-01-01t00:00:00Z", "1970-01-01T00:00:00z", "1970-01-01T00:00:00",
         "1970-01-01T24:00:00Z", "1970-01-01T23:59:60Z", "1970-01-01T00:00:00+23:59", "1970-01-01T00:00:00+24:00",
         "1970-01-01T00:00:00.0000000001Z", "1969-12-31T23:59:59.5Z", "1970-1-1T0:0:0Z", "1970-01-01 00:00:00Z",
         "1970-01-01T00:00:00+0100", "1900-02-29T00:00:00Z", "2000-02-29T00:00:00.123456Z", "10000-01-01T00:00:00Z"]
DURATIONS = ["0s", "1s", "-1s", "1.5s", "-0.5s", "-0s", "1.s", ".5s", "1", "s", "1.0000000001s", "315576000000s",
             "315576000001s", "-315576000000.999999999s", "1.000000001s", "1e3s", " 1s", "1 s", "--1s", "1.-5s", "0.-5s", "1.+5s"]
MASKS = ["", "a", "fooBar,bazQux", "foo_bar", "a,,b", ",", "a.bC", "a, b", "foo1", "foo_1", "a.b.c", "é"]


class Gen:
    def __init__(self, rng):
        self.r = rng

    def scalar_json(self, f):
        r = self.r
        if r.random() < 0.07:
            return r.choice(["null", "[]", "{}", "true", '"x"', "1", '""', "[null]"])
        t = f.type
        if t in (f.TYPE_DOUBLE, f.TYPE_FLOAT) or f.cpp_type in (f.CPPTYPE_INT32, f.CPPTYPE_INT64, f.CPPTYPE_UINT32, f.CPPTYPE_UINT64):
            text = r.choice([str(r.choice(INTS)), repr(r.choice(FLOATS)), r.choice(NUMBER_TEXT)])
            # Python reads an unquoted -0 as the integer 0 and loses the sign.
            return json.dumps(text) if r.random() < 0.5 or text == "-0" else text
        if t == f.TYPE_BOOL:
            return r.choice(["true", "false", '"true"', "1", "True"]) if r.random() < .3 else r.choice(["true", "false"])
        if t == f.TYPE_STRING:
            return self.quote_json(r.choice(STRINGS))
        if t == f.TYPE_BYTES:
            return json.dumps(r.choice(["", "AA==", "AA", "AAA=", "AAA", "-_-_", "+/+/", "AB==", "A", "A===", "AA=", " AA==", "AAAA\n", "AA==AA==", "/_+-", "AAAA===="]))
        names = [v.name for v in f.enum_type.values]
        return r.choice([json.dumps(r.choice(names)), str(r.choice([0, 1, 2, -1, 99, 2**31, "1.0", "1.5"])), '"NOPE"', json.dumps(r.choice(names).lower())])

    def quote_json(self, s):
        k = self.r.random()
        if k < 0.4:
            return json.dumps(s)
        if k < 0.7:
            return json.dumps(s, ensure_ascii=False)
        return '"' + self.r.choice(["\\u0041", "\\ud83d\\ude00", "\\ud83d", "\\ude00", "\\ud83dx", "\\/", "\\b\\f", "\\x41", "\t", "\\u00e", "\\'", "\\ud83d\\u0041", "\\u0000", "\\U0001"]) + '"'

    def json(self, d, depth=0):
        r = self.r
        n = d.full_name
        if n == "google.protobuf.Timestamp":
            return json.dumps(r.choice(TIMES))
        if n == "google.protobuf.Duration":
            return json.dumps(r.choice(DURATIONS))
        if n == "google.protobuf.FieldMask":
            return json.dumps(r.choice(MASKS))
        if n == "google.protobuf.Any":
            inner = r.choice(["Duration", "Int32Value", "Struct", "Value", "Empty", "Any", "Nope"])
            u = json.dumps(r.choice(["type.googleapis.com/", "", "x/"]) + "google.protobuf." + inner)
            return r.choice(["{}", '{"@type":%s}' % u, '{"@type":%s,"value":%s}' % (u, r.choice(['"1s"', "1", "{}", "null", '{"a":1}'])), '{"value":"1s","@type":%s}' % u, '{"@type":%s,"value":1,"x":2}' % u, '{"@type":1}', '{"@type":""}'])
        if n in ("google.protobuf.Struct", "google.protobuf.Value", "google.protobuf.ListValue"):
            v = self.any_json(depth)
            return v
        if n.startswith("google.protobuf.") and n.endswith("Value"):
            return self.scalar_json(d.fields_by_name["value"])
        if depth > 3:
            return "{}"
        parts = []
        for f in r.sample(list(d.fields), min(len(d.fields), r.choice([0, 1, 1, 2, 3]))):
            name = f.json_name if r.random() < .8 else f.name
            if f.message_type and f.message_type.GetOptions().map_entry:
                k, v = f.message_type.fields
                items = []
                for _ in range(r.choice([0, 1, 2])):
                    key = self.scalar_json(k)
                    if not key.startswith('"') and r.random() < .95:
                        key = json.dumps(key)
                    items.append(key + ":" + self.value(v, depth))
                val = "{" + ",".join(items) + "}"
            elif f.is_repeated:
                val = "[" + ",".join(self.value(f, depth) for _ in range(r.choice([0, 1, 2]))) + "]"
            else:
                val = self.value(f, depth)
            parts.append(json.dumps(name) + self.ws() + ":" + self.ws() + val)
            if r.random() < .02:
                parts.append(parts[-1])
        if r.random() < .03:
            parts.append(r.choice(['"unknown":1', '"unknown":[{"a":"\\ud800"}]', '"":1', "a:1", "", '"unknown":{"a":1,"a":2}', '"[ext]":1']))
        return "{" + (self.ws() + "," + self.ws()).join(parts) + "}"

    def ws(self):
        return self.r.choice(["", "", "", " ", "\n", "\t", "\r"]) if self.r.random() < .99 else self.r.choice(["\x0b", "\u00a0", "/**/", "//\n"])

    def any_json(self, depth):
        r = self.r
        if depth > 5 or r.random() < .5:
            return r.choice(["null", "1", "1.5", '"x"', "true", "[]", "{}", "1e400", '"NaN"', "NaN", str(2**63), "1e-7", "0.1", "1e21", "100000000000000000000"])
        if r.random() < .5:
            return "[" + ",".join(self.any_json(depth + 1) for _ in range(r.randrange(3))) + "]"
        return "{" + ",".join(self.quote_json(r.choice(STRINGS)) + ":" + self.any_json(depth + 1) for _ in range(r.randrange(3))) + "}"

    def value(self, f, depth):
        if f.message_type:
            return "null" if self.r.random() < .05 else self.json(f.message_type, depth + 1)
        return self.scalar_json(f)

    # Text format.
    def scalar_text(self, f):
        r = self.r
        if r.random() < .05:
            return r.choice(["{}", "[]", "x", "1", '""', "'a'", "true", "-x"])
        t = f.type
        if t == f.TYPE_BOOL:
            return r.choice(["true", "false", "t", "f", "True", "False", "1", "0", "TRUE", "2", "0x1", "01", "-1", "-0"])
        if t == f.TYPE_ENUM:
            return r.choice([r.choice(f.enum_type.values).name, "0", "1", "99", "-1", "NOPE", "0x1", str(2**31)])
        if t in (f.TYPE_STRING, f.TYPE_BYTES):
            lits = [r.choice(['"a"', "'b'", r'"\n\t\"\'"', r'"\x41\101"', r'"\xff"', r'"\377"', r'"\u00e9"', r'"\U0001F600"', r'"\ud83d\ude00"', r'"\ud83d"', r'"\U00110000"', '"é"', '"a\nb"', r'"\x"', '"', r'"\1"', r'"\0009"', r'"\x414"', r'"\a\b\f\v\r"', '"\x00"', r'"\u12"']) for _ in range(r.choice([1, 1, 2]))]
            return r.choice(["", " ", "\n"]).join(lits)
        text = r.choice([str(r.choice(INTS)), repr(r.choice(FLOATS)), r.choice(NUMBER_TEXT)])
        unsigned = f.cpp_type in (f.CPPTYPE_UINT32, f.CPPTYPE_UINT64)
        return "0" if unsigned and text == "-0" else text

    def text(self, d, depth=0):
        r = self.r
        if depth > 3:
            return ""
        parts = []
        for f in r.sample(list(d.fields), min(len(d.fields), r.choice([0, 1, 1, 2, 3]))):
            name = f.message_type.name if f.type == f.TYPE_GROUP and r.random() < .7 else f.name
            if f.message_type:
                o, c = r.choice(["{}", "{}", "<>"]) if r.random() < .98 else ("{", ">")
                val = r.choice(["", ":", ": "]) + o + self.text(f.message_type, depth + 1) + c
            elif f.is_repeated and r.random() < .4:
                val = ":[" + r.choice([",", ", ", ",,"] if r.random() < .1 else [","]).join(self.scalar_text(f) for _ in range(r.randrange(3))) + r.choice(["]", "]", "]", ",]"])
            else:
                val = r.choice([":", ": ", " : ", ":#c\n"]) + self.scalar_text(f)
            parts.append(name + val)
        if r.random() < .03:
            parts.append(r.choice(["unknown: 1", "1: 2", "[a.b]: 1", "[type.googleapis.com/google.protobuf.Duration] { seconds: 1 }", ";", ","]))
        return r.choice([" ", "\n", ", ", "; ", ","]).join(parts)

    # Wire format.
    def wire(self, d, depth=0):
        r = self.r
        entry = d.GetOptions().map_entry
        out = b""
        for _ in range(r.choice([0, 1, 2, 3, 5])):
            # upb alone keeps a map entry with unknown fields as unknown bytes.
            if r.random() < .06 and not entry:
                n = r.choice([1, 9999, 536870911, 0, 19000, 201])
                w = r.randrange(8)
                out += varint(n << 3 | w) + self.raw(w, n, depth)
                continue
            if not d.fields:
                break
            f = r.choice(list(d.fields))
            n = f.number
            packable = f.type not in (f.TYPE_STRING, f.TYPE_BYTES, f.TYPE_MESSAGE, f.TYPE_GROUP)
            if f.type == f.TYPE_GROUP:
                body = self.wire(f.message_type, depth + 1) if depth < 4 else b""
                out += varint(n << 3 | 3) + body + varint((n if r.random() < .97 else n + 1) << 3 | 4)
                continue
            if f.type == f.TYPE_MESSAGE:
                body = self.wire(f.message_type, depth + 1) if depth < 4 else b""
                out += field(n, body)
            elif packable and f.is_repeated and r.random() < .5:
                out += field(n, b"".join(self.scalar_wire(f) for _ in range(r.randrange(4))))
            elif f.type in (f.TYPE_STRING, f.TYPE_BYTES):
                valid = [b"", b"a", "é😀".encode(), b"y" * 40]
                # Proto2 accepts invalid UTF-8, but Python cannot print it.
                lenient = f.type == f.TYPE_STRING and f.file.package.endswith("proto2")
                out += field(n, r.choice(valid if lenient else valid + INVALID_UTF8))
            else:
                w = {f.TYPE_DOUBLE: 1, f.TYPE_FIXED64: 1, f.TYPE_SFIXED64: 1, f.TYPE_FLOAT: 5, f.TYPE_FIXED32: 5, f.TYPE_SFIXED32: 5}.get(f.type, 0)
                out += varint(n << 3 | w) + self.scalar_wire(f)
        if r.random() < .1 and out and not entry:
            i = r.randrange(len(out))
            out = r.choice([out[:i], out[:i] + bytes([r.randrange(256)]) + out[i + 1:], out[:i] + out[i + 1:]])
        return out

    def scalar_wire(self, f):
        r = self.r
        if f.type in (f.TYPE_DOUBLE, f.TYPE_FIXED64, f.TYPE_SFIXED64):
            return r.choice([struct.pack("<d", r.choice(FLOATS + [math.nan, math.inf])), r.randbytes(8)])
        if f.type in (f.TYPE_FLOAT, f.TYPE_FIXED32, f.TYPE_SFIXED32):
            return r.choice([struct.pack("<f", r.choice([0.0, -0.0, 1.5, math.nan, -math.inf])), r.randbytes(4)])
        if r.random() < .05:
            return r.choice([b"\x80\x00", b"\xff" * 9 + b"\x01", b"\xff" * 9 + b"\x7f", b"\x80" * 9 + b"\x02", b"\xff" * 10 + b"\x01", b"\x81\x80\x80\x80\x80\x80\x80\x80\x80\x00"])
        return varint(r.choice(INTS + [2, 3]))

    def raw(self, w, n, depth):
        r = self.r
        if w == 0:
            return varint(r.choice(INTS))
        if w in (1, 5):
            return r.randbytes(8 if w == 1 else 4)
        if w == 2:
            b = r.randbytes(r.randrange(5))
            size = varint(len(b))
            if r.random() < .05:
                size = bytes([size[0] | 128]) + b"\x80" * r.randrange(6) + b"\x00"
            return size + b
        if w == 3:
            return varint(5 << 3) + varint(7) + varint(n << 3 | 4)
        return b""


def wire_verdict(cls, peer, name, data):
    """True or False if only pbrs or only Google accepts, None if they agree."""
    try:
        cls.FromString(data)
        google = True
    except Exception:
        google = False
    ours = peer.run(name, "wire", data, "wire")[0] == 3
    return None if ours == google else ours


def wire_value_differs(cls, peer, name, data):
    try:
        want = cls.FromString(data)
    except Exception:
        return False
    tag, body = peer.run(name, "wire", data, "wire")
    if tag != 3:
        return False
    return cls.FromString(body).SerializeToString(deterministic=True) != want.SerializeToString(deterministic=True)


def shrink(data, fails):
    """Remove chunks while the difference remains."""
    size = max(len(data) // 2, 1)
    while size:
        at = 0
        while at < len(data):
            smaller = data[:at] + data[at + size:]
            if fails(smaller):
                data = smaller
            else:
                at += size
        size //= 2
    return data


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--seconds", type=float, default=30)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--kind", action="append", choices=["json", "text", "wire"])
    p.add_argument("--show", type=int, default=3, help="examples to print for each difference")
    p.add_argument("--binary", default=os.path.join(ROOT, "target/release/conformance"))
    p.add_argument("--descriptors")
    a = p.parse_args()
    fds = a.descriptors or max(glob.glob(os.path.join(ROOT, "target/release/build/**/conformance_fds.bin"), recursive=True), key=os.path.getmtime)
    pool = load_pool(fds)
    gen = Gen(random.Random(a.seed))
    peers = {"generated": Peer(a.binary), "dynamic": Peer(a.binary, "--dynamic")}
    classes = {n: message_factory.GetMessageClass(pool.FindMessageTypeByName(n)) for n in TYPES}
    seen = collections.defaultdict(list)
    counts = collections.Counter()
    end = time.time() + a.seconds

    def report(key, *detail):
        counts[key] += 1
        if len(seen[key]) < a.show:
            seen[key].append(detail)

    def canon(message):
        return message.SerializeToString(deterministic=True)

    while time.time() < end:
        kind = gen.r.choice(a.kind or ["json", "text", "wire"])
        name = gen.r.choice(TYPES)
        cls = classes[name]
        try:
            payload = getattr(gen, kind)(cls.DESCRIPTOR)
            payload = payload.encode("utf-8") if kind != "wire" else payload
        except UnicodeEncodeError:
            continue
        ignore = kind == "json" and gen.r.random() < .2
        want, error = cls(), None
        try:
            if kind == "wire":
                want.ParseFromString(payload)
            elif kind == "json":
                json_format.Parse(payload.decode(), want, descriptor_pool=pool, ignore_unknown_fields=ignore)
            else:
                text_format.Parse(payload.decode(), want, descriptor_pool=pool)
        except Exception as e:  # every reference rejection counts, whatever its type
            error = f"{type(e).__name__}: {e}"
        counts[f"ran {kind} {'reject' if error else 'accept'}"] += 1
        for label, peer in peers.items():
            short = name.rsplit(".", 1)[1]
            tag, body = peer.run(name, kind, payload, "wire", ignore)
            if (tag == 1) != (error is not None):
                if kind == "wire":
                    payload = shrink(payload, lambda data: wire_verdict(cls, peer, name, data) == (tag != 1))
                report(f"{kind} {label} {'accepts' if error else 'rejects'}", short, payload, error or body)
                continue
            if error:
                continue
            got = cls()
            got.ParseFromString(body)
            if canon(got) != canon(want):
                if kind == "wire":
                    payload = shrink(payload, lambda data: wire_value_differs(cls, peer, name, data))
                    body = peer.run(name, kind, payload, "wire")[1]
                    want = cls.FromString(payload)
                report(f"{kind} {label} value", short, payload, body, canon(want))
                continue
            for out in ("json", "text"):
                tag, body = peer.run(name, kind, payload, out, ignore)
                try:
                    if out == "json":
                        ref = json_format.MessageToJson(want, descriptor_pool=pool)
                    else:
                        ref = text_format.MessageToString(want, descriptor_pool=pool)
                    ref_error = None
                except Exception as e:
                    ref_error = f"{type(e).__name__}: {e}"
                if (tag == 6) != (ref_error is not None):
                    report(f"{kind}->{out} {label} {'prints' if ref_error else 'refuses'}", short, payload, body, ref_error)
                    continue
                if ref_error:
                    continue
                try:
                    mine, theirs = cls(), cls()
                    if out == "json":
                        json_format.Parse(body.decode(), mine, descriptor_pool=pool)
                        json_format.Parse(ref, theirs, descriptor_pool=pool)
                    else:
                        text_format.Parse(body.decode(), mine, descriptor_pool=pool)
                        text_format.Parse(ref, theirs, descriptor_pool=pool)
                except Exception as e:
                    report(f"{kind}->{out} {label} unreadable", short, payload, body, str(e))
                    continue
                if canon(mine) != canon(theirs):
                    report(f"{kind}->{out} {label} value", short, payload, body, ref)
    for key in sorted(counts):
        print(f"{counts[key]:7} {key}")
    for key, items in sorted(seen.items()):
        print(f"\n== {key}")
        for item in items:
            for part in item:
                print("  ", repr(part)[:400])
            print()
    return bool(seen)


if __name__ == "__main__":
    raise SystemExit(main())
