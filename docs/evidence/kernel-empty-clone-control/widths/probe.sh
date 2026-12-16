#!/usr/bin/env bash
set -euo pipefail
export base=a332b64237f135a716f9e9af3102ce1a24ef0b25
export work=$(cd "$(dirname "$0")" && pwd)
export ukx=docs/evidence/kernel-byte-payloads
export candidate=$1
mode=clone
[[ $candidate =~ ^(unique|blocks|group|many)$ && $stage == /* ]]
d="$stage/$candidate/$mode"
mkdir -p "$stage/$candidate"
sed -e "s/^before=.*/before=$base/" -e 's|^here=.*|here=$ukx|' \
    -e '/^        git archive "\$after"/c\        patch -d "$out/arm" -p1 --fuzz=0 --batch < "$work/$candidate/edit.patch"' \
    -e 's|{layout,decode}|{arena,layout,decode}|' -e '/^    for suite in bytes numeric/s/bytes numeric/bytes/' \
    -e '/^    mkdir.*numeric$/d' -e '/^[(]cd /d' \
    -e '/^sed -i "s\/, op=/a sed -i "s/^PROFILE =.*/PROFILE = [\x27unique1024\x27, \x27pairs1024\x27, \x27split1024\x27, \x27draw32\x27, \x27same1024\x27, \x27long32\x27, \x27labels16\x27]/" "$out/profile.py"' \
 "$ukx/build.sh" |bash -s -- "$d" "$mode" > "$d.log" 2>&1 || { tail -20 "$d.log"|cut -c1-142;exit 1; }
for arm in base fast;do
  python3 -B "$d/profile.py" "$d/extras" "$arm" > "$d/extras/$arm.jsonl"
done
bash docs/evidence/kernel-payload-lifetime/widths.sh "$d" > "$stage/$candidate/widths.jsonl"
(
    cd "$d"
    sha256sum -c "$work/data.sha256" --quiet
    sha256sum arm/src/runtime/{layout,decode,arena}.rs peer wide bytes/desc \
        bytes/{base,fast}/{time,count,heap} probe/Cargo.lock probe/src/packed.u.pb.rs profile.py
) > "$stage/$candidate/pins.sha256"
