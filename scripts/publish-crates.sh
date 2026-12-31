#!/usr/bin/env bash
# Publish workspace crates to crates.io in dependency order.
#
# Names and versions come from each crate's [package] table, not literals.
# If a version is already on the index, skip the real upload (idempotent retry).
# DRY_RUN=1 still packs so a no-publish rehearsal names exact .crate artifacts.
#
# Usage:
#   DRY_RUN=1 ./scripts/publish-crates.sh
#   CARGO_REGISTRY_TOKEN=... ./scripts/publish-crates.sh
#   RELEASE_TAG=v0.1.0 ./scripts/publish-crates.sh   # tag must match a crate version
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

DRY_RUN="${DRY_RUN:-0}"
case "$DRY_RUN" in
  0|1) ;;
  *)
    echo "::error::DRY_RUN must be 0 (publish) or 1 (offline package only)" >&2
    exit 2
    ;;
esac
UA="pure-protobuf-release/1"

pkg_field() {
  local manifest="$1" field="$2"
  awk -v field="$field" '
    $0 == "[package]" { inpkg=1; next }
    /^\[/ { inpkg=0 }
    inpkg && $1 == field && $2 == "=" {
      gsub(/"/, "", $3)
      print $3
      exit
    }
  ' "$manifest"
}

# Ordered: the core first, and the derive macro before protobuf-tonic, which
# re-exports it. The build crate comes last because its output needs the others.
MANIFESTS=(
  "${ROOT}/Cargo.toml"
  "${ROOT}/protobuf-tonic-derive/Cargo.toml"
  "${ROOT}/protobuf-tonic/Cargo.toml"
  "${ROOT}/pbrs-grpc/Cargo.toml"
  "${ROOT}/protobuf-tonic-build/Cargo.toml"
)

declare -a NAMES=()
declare -a VERS=()
for manifest in "${MANIFESTS[@]}"; do
  name="$(pkg_field "$manifest" name)"
  ver="$(pkg_field "$manifest" version)"
  if [[ -z "$name" || -z "$ver" ]]; then
    echo "::error::failed to parse name/version from ${manifest}" >&2
    exit 1
  fi
  echo "Manifest ${manifest}: ${name} ${ver}"
  NAMES+=("$name")
  VERS+=("$ver")
done

# Reject stale constraints between our crates before any package, registry
# request, or upload. This leaves the name/version skip below intact for safe
# partial-release retries.
python3 - "${MANIFESTS[@]}" <<'PY'
import sys
import tomllib
from pathlib import Path

manifests = [Path(argument).resolve() for argument in sys.argv[1:]]
packages = [tomllib.loads(manifest.read_text()) for manifest in manifests]
order = [package["package"]["name"] for package in packages]
core = order[0]
versions = {package["package"]["name"]: package["package"]["version"] for package in packages}
roots = {name: manifest.parent for name, manifest in zip(order, manifests)}
required = {
    ("protobuf-tonic", "dependencies"): {core, "protobuf-tonic-derive"},
    ("protobuf-tonic", "build-dependencies"): {core},
    ("pbrs-grpc", "dependencies"): {core},
    ("pbrs-grpc", "build-dependencies"): {core},
}
for name, manifest, package in zip(order, manifests, packages):
    for section in ("dependencies", "build-dependencies"):
        dependencies = package.get(section, {})
        ours = versions.keys() & dependencies.keys() | required.get((name, section), set())
        for dependency in sorted(ours):
            where = f"{name} {section}.{dependency}"
            if dependency not in versions:
                raise SystemExit(f"::error::{dependency} is not published by this script")
            if order.index(dependency) >= order.index(name):
                raise SystemExit(f"::error::{where} must be published before {name}")
            value = dependencies.get(dependency)
            version = versions[dependency]
            if not isinstance(value, dict) or value.get("version") not in (version, f"={version}"):
                raise SystemExit(f"::error::{where} must require version {version}")
            path = value.get("path")
            if not isinstance(path, str) or (manifest.parent / path).resolve() != roots[dependency]:
                raise SystemExit(f"::error::{where} must point to the {dependency} crate")
print(f"Both adapters require {core} {versions[core]} for runtime and code generation")
PY

if [[ -n "${RELEASE_TAG:-}" ]]; then
  tag="${RELEASE_TAG#v}"
  match=0
  for ver in "${VERS[@]}"; do
    if [[ "$ver" == "$tag" ]]; then
      match=1
      break
    fi
  done
  if [[ "$match" -ne 1 ]]; then
    echo "::error::tag '${RELEASE_TAG}' does not match any crate version: ${NAMES[*]} ${VERS[*]}" >&2
    echo "Adapters are not lockstep with pbrs; tag v<version> of a crate you are actually publishing." >&2
    exit 1
  fi
  echo "Tag ${RELEASE_TAG} matches a manifest version"
fi

if [[ "$DRY_RUN" == "1" ]]; then
  # A local registry patch rewrites Cargo.lock even when it is unused by this
  # workspace. Pack on a clean disposable checkout instead of mutating HEAD.
  # A Git hook may export settings for a different index or working tree.
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_PREFIX
  release_sha="$(git rev-parse --verify HEAD)"
  shipping_sources=(
    Cargo.toml Cargo.lock build.rs src README.md LICENSE-APACHE LICENSE-MIT clippy.toml rustfmt.toml
    vendor/google protobuf-tonic protobuf-tonic-derive protobuf-tonic-build pbrs-grpc examples/greeter
  )
  if ! git diff --quiet "$release_sha" -- "${shipping_sources[@]}" ||
     [[ -n "$(git ls-files --others --exclude-standard -- "${shipping_sources[@]}")" ]]; then
    echo "::error::dry-run requires committed crate sources; refusing to package a stale HEAD" >&2
    exit 1
  fi

  staging="$(mktemp -d "${TMPDIR:-/tmp}/pbrs-release-stage.XXXXXX")"
  staging="$(cd "$staging" && pwd -P)"
  staging_added=0
  cleanup_staging() {
    if [[ "$staging_added" == "1" ]]; then
      git worktree remove --force "$staging" || {
        echo "::error::failed to remove dry-run worktree $staging" >&2
        return 1
      }
    fi
    if [[ -d "$staging" ]]; then
      rmdir "$staging" || {
        echo "::error::failed to remove dry-run staging directory $staging" >&2
        return 1
      }
    fi
  }
  trap cleanup_staging EXIT
  git worktree add --quiet --detach --no-checkout "$staging" "$release_sha"
  staging_added=1
  git -C "$staging" read-tree --no-sparse-checkout HEAD

  # A sparse or assume-unchanged caller cannot supply a complete inventory.
  # Only the disposable worktree's index gets skip-worktree bits.
  full_source=0
  if git ls-files -v -z | python3 -c 'import sys
entries = sys.stdin.buffer.read().split(b"\0")
sys.exit(not any(entries) or any(e and not e.startswith(b"H ") for e in entries))'; then
    full_source=1
  fi
  omit_evidence=0
  if [[ "$full_source" == 1 && -d "$ROOT/docs/evidence" ]]; then
    omit_evidence=1
    git -C "$staging" ls-files -z -- docs/evidence |
      git -C "$staging" update-index --skip-worktree -z --stdin
  fi
  git -C "$staging" checkout-index --all --index

  if [[ "$full_source" == 1 ]]; then
    inventory() {
      (cd "$1" && cargo package -p "$2" --list --offline --locked)
    }
    for name in "${NAMES[@]}"; do
      if ! expected="$(inventory "$ROOT" "$name")"; then
        echo "::error::cannot verify committed package inputs for $name" >&2
        exit 1
      fi
      if staged="$(inventory "$staging" "$name")" && [[ "$expected" == "$staged" ]]; then
        continue
      fi
      # A new manifest include, remapped README, or workspace member may
      # need an omitted file. Restore the complete tree and ask Cargo again.
      if [[ "$omit_evidence" == 1 ]]; then
        echo "Restoring docs/evidence for the committed Cargo packages"
        git -C "$staging" ls-files -z -- docs/evidence |
          git -C "$staging" update-index --no-skip-worktree -z --stdin
        git -C "$staging" ls-files -z -- docs/evidence |
          git -C "$staging" checkout-index --index -z --stdin
        omit_evidence=0
        if staged="$(inventory "$staging" "$name")" && [[ "$expected" == "$staged" ]]; then
          continue
        fi
      fi
      echo "::error::package inputs for $name differ from the committed checkout" >&2
      exit 1
    done
  fi

  package_target="${CARGO_TARGET_DIR:-$ROOT/target}"
  if [[ "$package_target" != /* ]]; then
    package_target="$ROOT/$package_target"
  fi
  for i in "${!NAMES[@]}"; do
    name="${NAMES[$i]}"
    ver="${VERS[$i]}"
    package_args=(package -p "$name" --no-verify --offline --allow-dirty)
    # Our other crates may not be on crates.io yet. Use their staged copies.
    for ((j = 0; j < i; j++)); do
      if grep -q "^${NAMES[$j]} = " "${MANIFESTS[$i]}"; then
        crate_dir="$(dirname "${MANIFESTS[$j]}")"
        package_args+=(--config "patch.crates-io.${NAMES[$j]}.path=\"${staging}${crate_dir#"$ROOT"}\"")
      fi
    done
    (cd "$staging" && CARGO_TARGET_DIR="$package_target" cargo "${package_args[@]}")
    echo "dry-run packed ${package_target}/package/${name}-${ver}.crate"
  done
  exit 0
fi

already_on_index() {
  local name="$1" ver="$2" code
  if ! code="$(curl --connect-timeout 5 --max-time 20 -sS -o /dev/null -w '%{http_code}' -A "$UA" \
    "https://crates.io/api/v1/crates/${name}/${ver}")"; then
    echo "::error::crates.io API request failed for ${name} ${ver}; refusing to publish without an index check" >&2
    return 2
  fi
  case "$code" in
    200) return 0 ;;
    404) return 1 ;;
    *)
      echo "::error::crates.io API returned HTTP ${code} for ${name} ${ver}; refusing to publish" >&2
      return 2
      ;;
  esac
}

wait_for_index() {
  local name="$1" ver="$2" i status
  for i in $(seq 1 30); do
    if already_on_index "$name" "$ver"; then
      echo "${name} ${ver} is live on crates.io"
      return 0
    else
      status=$?
      if [[ "$status" -ne 1 ]]; then
        return "$status"
      fi
    fi
    echo "Waiting for crates.io index ${name} ${ver} (${i}/30)..."
    sleep 10
  done
  echo "::error::crates.io API does not yet show ${name} ${ver}" >&2
  return 1
}

for i in "${!NAMES[@]}"; do
  name="${NAMES[$i]}"
  ver="${VERS[$i]}"

  if already_on_index "$name" "$ver"; then
    echo "${name} ${ver} already on crates.io — skipping upload (idempotent)"
    # A fresh-runner retry has no archive from the earlier upload. Retain a
    # package from this checkout for complete release artifacts, without a token.
    # Repacking does not establish equality with the registry's existing bytes.
    cargo package -p "$name" --no-verify
    continue
  else
    status=$?
    if [[ "$status" -ne 1 ]]; then
      exit "$status"
    fi
  fi

  if [[ -z "${CARGO_REGISTRY_TOKEN:-}" ]]; then
    echo "::error::CARGO_REGISTRY_TOKEN is not set (map from secret CRATES_IO_TOKEN)" >&2
    exit 1
  fi

  cargo publish -p "$name"
  package_target="${CARGO_TARGET_DIR:-$ROOT/target}"
  if [[ "$package_target" != /* ]]; then
    package_target="$ROOT/$package_target"
  fi
  if [[ ! -f "${package_target}/package/${name}-${ver}.crate" ]]; then
    if [[ -f "${package_target}/package/tmp-crate/${name}-${ver}.crate" ]]; then
      cp -p "${package_target}/package/tmp-crate/${name}-${ver}.crate" "${package_target}/package/${name}-${ver}.crate"
    else
      cargo package -p "$name" --no-verify
    fi
  fi
  wait_for_index "$name" "$ver"
done
