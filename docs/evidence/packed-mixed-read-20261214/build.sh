#!/usr/bin/env bash
# Hold the two PK-04av consumers fixed and advance the source revision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prior="$here/../packed-short-read-20261214/build.sh"
sed 's/^base=.*/base=4bcc532f64f760a2545ef0aa86522fadf7426006/' "$prior" > paired-build.sh
bash -c 'source paired-build.sh' "$prior" "$@"
