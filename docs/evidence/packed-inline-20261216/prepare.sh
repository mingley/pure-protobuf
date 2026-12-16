set -euo pipefail
repo=$1
rev=d4465f741da3aa18d80d0d60659437424d550126
suite="$repo/docs/evidence/packed-split-20261216"
sed "s/^rev=.*/rev=$rev/" "$suite/prep.sh" >fixture.sh
bash fixture.sh "$repo"
proof=src/tests/proof/codec_benchmark
sed -i '/^\[dependencies\]/,/^\[build-dependencies\]/{/^pbrs = /s/ }$/, default-features = false, features = ["json", "text"] }/;}; /^\[build-dependencies\]/,/^\[profile.release\]/{/^pbrs = /s/ }$/, default-features = false, features = ["codegen"] }/;}' "$proof/Cargo.toml"
sed -e '/^.\/"\$1" pbrs/d' "$suite/build.sh" >build.sh
