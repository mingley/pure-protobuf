#!/usr/bin/env bash
# Only the noinline clone/drop function is counted in either process.
set -euo pipefail
out=${1:?directory from build.sh}
dest=${2:?new folder for profiles}
mkdir "$dest"
export LC_ALL=C
jem=${JEMALLOC:-/usr/lib/x86_64-linux-gnu/libjemalloc.so.2}
test -r "$jem"
sha256sum "$jem" | cut -c1-64 > "$dest/jemalloc.sha256"
for name in unique8 unique256 unique1024 split1024 pairs1024 empty1024 draw32 long32 b1024-8; do
    suite=extras
    if [[ "$name" == b1024-8 ]]; then suite=bytes; fi
    src="$out/$suite/data/$name"
    "$out/bytes/base/time" "$src" check
    "$out/peer" "$out/bytes/desc" "$src"
    for alloc in glibc jemalloc; do
        preload=
        if [[ $alloc == jemalloc ]]; then preload=$jem; fi
        for peer in rust upb; do
            if [[ $peer == rust ]]; then
                cmd=("$out/bytes/base/time" "$src" read 272 profile)
            else
                # n=1 results in 16 warmups and 256 measured calls.
                cmd=("$out/peer" "$out/bytes/desc" "$src" 1)
            fi
            file="$dest/$name-$alloc-$peer.cg"
            LD_PRELOAD="$preload" valgrind --tool=callgrind --quiet --collect-atstart=no \
                '--toggle-collect=*record_window*' --compress-pos=no --compress-strings=no \
                --separate-callers=32 --callgrind-out-file="$file" "${cmd[@]}" >/dev/null
            # Strip local paths and process IDs before archiving.
            sed -E -e '/^(pid|cmd|creator):/d' -e 's@^((c)?ob=).*/@\1@' "$file" | gzip -n > "$file.gz"
            rm -- "$file"
        done
    done
    echo "$name"
done
