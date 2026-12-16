set -euo pipefail
repo=$1
rev=5dda141618931513edd161b4017a2841d847e750
suite="$repo/docs/evidence/packed-split-20261216"
sed "s/^rev=.*/rev=$rev/" "$suite/prep.sh" >fixture.sh
bash fixture.sh "$repo"
proof=src/tests/proof/codec_benchmark
sed -i '/^\[dependencies\]/,/^\[build-dependencies\]/{/^pbrs = /s/ }$/, default-features = false, features = ["json", "text"] }/;}; /^\[build-dependencies\]/,/^\[profile.release\]/{/^pbrs = /s/ }$/, default-features = false, features = ["codegen"] }/;}' "$proof/Cargo.toml"
sed -e '/^.\/"\$1" pbrs/d' "$suite/build.sh" >build.sh
