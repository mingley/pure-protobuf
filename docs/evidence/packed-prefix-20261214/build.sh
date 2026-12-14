#!/usr/bin/env bash
# Run base first in a new directory. Reuse the PK-04am schema and public operations.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
prior="$here/../packed-sparse-input-20261214"
base=b8b3bbdbf15058640ccf831928f247ad5825691f
consumer=src/tests/proof/codec_benchmark
case "${1:-}" in
    base)
        source <(sed -n '/^    base)/,/^        ;;/p' "$prior/build.sh" | sed '1d;$d')
        ;;
    separate|compact|guard|combined|split|nested)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        gzip -dc "$here/$1/variant.patch.gz" | patch --batch --fuzz=0 -d src -p1
        set -- trial
        ;;
    trial)
        test -x samples/base.time && test ! -f samples/trial.time || exit 2
        git -C "$repo" diff "$base" a554a82f721734ed6524dbc866c05289af5f71bd -- src/packed.rs | patch --batch --fuzz=0 -d src -p1
        ;;
    *) exit 2 ;;
esac
sed -e '/let wide =/a\    let pair = strip(\&mut mode, "pair");\n    let triple = strip(\&mut mode, "triple");' \
    -e 's/let id = if wide { 300 } else { 7 };/let ids = if wide { vec![300] } else if pair { vec![7, 9] } else if triple { vec![7, 8, 9] } else { vec![7] };/' \
    -e 's/ids: vec!\[id\]/ids: ids.clone()/' -e 's/fixture.ids.push(id)/fixture.ids = ids/' \
    "$prior/batch.rs" > batch.rs
source <(sed -n '/^# Use the earlier consumers/,$p' "$prior/build.sh" |
    sed -e 's|"$here/batch.rs"|batch.rs|' -e 's/batchparse 65536/batchwideparse 65536/' \
        -e 's/parse one int32 then/parse ID 300 then/')
