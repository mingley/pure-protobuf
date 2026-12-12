#!/usr/bin/env bash
set -euo pipefail
test "$(protoc --version)" = "libprotoc 35.1"
schema=tests/frontend_corpus/proto/protobuf
proto=google/protobuf/test_messages_proto3.proto
message=protobuf_test_messages.proto3.TestAllTypesProto3
tmp=$(mktemp -d)
trap 'rm -f -- "$tmp"/{input,expected,bad,decoded,actual,error}; rmdir "$tmp"' EXIT
# Child tag 27, two runs of field 76 and an int32 on the parent.
printf '\xda\x01\x08\xe2\x04\x01\x01\xe2\x04\x01\x02\x08\x07' > "$tmp/input"
printf '\x08\x07\xda\x01\x05\xe2\x04\x02\x01\x02' > "$tmp/expected"
printf '\xda\x01\x08\xe2\x04\x01\x01\xe2\x04\x01\x80\x08\x07' > "$tmp/bad"
protoc -I "$schema" --decode="$message" "$proto" < "$tmp/input" > "$tmp/decoded"
cat "$tmp/decoded"
protoc -I "$schema" --encode="$message" "$proto" < "$tmp/decoded" > "$tmp/actual"
cmp "$tmp/expected" "$tmp/actual"
if protoc -I "$schema" --decode="$message" "$proto" < "$tmp/bad" > /dev/null 2>"$tmp/error"; then
    echo "truncated child accepted" >&2
    exit 1
fi
grep -q "Failed to parse input" "$tmp/error"
echo "Canonical bytes match. Incomplete child rejected."
