#!/usr/bin/env bash
# Build C upb from three protobuf releases with a recent clang and link-time
# optimization. Newer releases need clang 22 for their fast parser.
# Usage: bench/kernel/peers.sh EXISTING_OUTPUT CLANG...
# The second part is a compiler command, such as clang-22 or
# "python3 -m ziglang cc -target x86_64-linux-gnu -mcpu=baseline".
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:?existing absolute output directory} && shift
[[ $out == /* && -d $out && $# -gt 0 ]] || { echo 'Pass an existing absolute path and a compiler' >&2; exit 1; }
flags=(-O3 -flto -DNDEBUG -DUPB_ENABLE_FASTTABLE)
"$@" --version | head -1 >> "$out/versions.txt"

build() {
    local role=$1 commit=$2 src="$out/src-$1" objects="$out/obj-$1" file
    git init -q "$src"
    git -C "$src" fetch -q --depth 1 https://github.com/protocolbuffers/protobuf "$commit"
    git -C "$src" checkout -q "$commit"
    echo "$role $commit" >> "$out/versions.txt"
    local bootstrap="$src/upb/reflection/cmake"
    local include=(-I"$src" -I"$bootstrap" -I"$src/third_party/utf8_range")
    local files=("$bootstrap"/google/protobuf/*.upb_minitable.c "$src/third_party/utf8_range/utf8_range.c")
    while read -r file; do files+=("$src/$file"); done < <(
        sed -n '/set(libupb_srcs/,/^)/s/^ *${protobuf_SOURCE_DIR}\/\(.*\.c\)$/\1/p' "$src/src/file_lists.cmake")
    for file in "$src"/upb/wire/decode_fast/*.c; do
        # The selector only serves upb's own generator.
        [[ $file == */select.c || " ${files[*]} " == *" $file "* ]] || files+=("$file")
    done
    mkdir -p "$objects"
    printf '%s\0' "${files[@]}" | xargs -0 -P "${CARGO_BUILD_JOBS:-3}" -I{} \
        sh -c 'file=$1 dir=$2; shift 2; "$@" -c "$file" -o "$dir/$(echo "$file" | cksum | tr " " -).o"' \
        _ {} "$objects" "$cc" "${args[@]}" "${flags[@]}" "${include[@]}"
    peer() { "$cc" "${@:2}" "${flags[@]}" "${include[@]}" "$root/bench/kernel/peer.c" "$objects"/*.o -lm -o "$out/$1"; }
    peer "$role" "${args[@]}"
    peer "$role-alloc" "${args[@]}" -DCOUNT
    if [[ $role == upb-main ]]; then peer upb-reuse "${args[@]}" -DREUSE; peer upb-reuse-alloc "${args[@]}" -DCOUNT; fi
}
cc=$1 args=("${@:2}")
build upb-35 35cd01f9fe9afbeea38cc7b979a3b6bfcde82c03
build upb-36 2c74169b34066ceb8ddb6b882fcb3fb32d737a55
build upb-main e64331e8f0843d425d189f9724232fcacba0d1fc
