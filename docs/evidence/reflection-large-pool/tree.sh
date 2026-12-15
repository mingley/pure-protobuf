#!/usr/bin/env bash
# Test the alternative only in the extracted consumer copy.
set -euo pipefail
test "$1" = probe/pbrs-0.2.4/src/dynamic.rs
grep -Fq 'slots: HashMap<usize, OnceLock<Arc<DynamicTable>>>' "$1"
sed -i -e 's/{BTreeMap, BTreeSet, HashMap}/{BTreeMap, BTreeSet}/' -e 's/slots: HashMap</slots: BTreeMap</' "$1"
