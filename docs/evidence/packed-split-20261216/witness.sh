set -euo pipefail
repo=$1
rev=141f2434e892f9ac433e24653ef02e51634e0c57
opts=(--edition 2024 --test --cfg pbrs_std --cfg 'feature="std"' --cfg 'feature="conformance"')
for dir in target/release/build/*/*/out;do opts+=(-L "dependency=$dir");done
for name in repeated_storage runtime;do
    git -C "$repo" show "$rev:tests/$name.rs" > "$name.rs"
    found=no
    for lib in target/release/build/pbrs/*/out/*.rlib;do
        for bytes in target/release/build/bytes/*/out/*.rlib;do
            if rustc "${opts[@]}" --extern pbrs="$lib" --extern bytes="$bytes" "$name.rs" -o "$name" 2>"$name.log";then
                found=yes
                echo "$lib $bytes"
                break 2
            fi
        done
    done
    if [[ $found == no ]];then head -20 "$name.log";exit 1;fi
    "./$name" --quiet
done
