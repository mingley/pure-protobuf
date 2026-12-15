#!/usr/bin/env bash
# Run from an empty scratch directory. Reuse all 53 PK-04an controls.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=${1:?supply the absolute path to the pure-protobuf checkout}
study="$repo/docs/evidence/packed-prefix-20261214"
base=df6f4520fc98c1a852f4c050d76dce6a2079c305
test ! -e samples && test ! -e src && test ! -e target || exit 2
for role in base trial; do
    if [[ $role == trial ]]; then
        gzip -dc "$here/flags.patch.gz" | patch --batch --fuzz=0 -d src -p1
    fi
    # Keep the earlier fixture, public calls, flags and counter windows.
    # Substitute just the checkout pin and the experiment being tested.
    sed -e "s/^base=.*/base=$base/" -e '/git -C .* diff .*src\/packed.rs/d' \
        "$study/build.sh" | bash -c 'source /dev/stdin' "$study/build.sh" "$role"
    (cd samples && python3 -B "$study/prefix.py" --profile "$role")
done
(cd samples && python3 -B "$study/prefix.py" --work)
