#!/usr/bin/env bash
# Build exact revisions from an already-cloned Whisk fork, without sharing target directories.
set -euo pipefail

source_repo=$(git -C "${1:?usage: bash build.sh REPO EMPTY_BUILD_DIRECTORY [labels...]}" rev-parse --show-toplevel)
bundle_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
build_root=$(mkdir -p -- "${2:?choose a new build directory}" && cd -- "$2" && pwd)
shift 2
if (($# == 0)); then set -- current batch; fi

for label; do
    case "$label" in
        historical) revision=672f79fe523e02f3248125f64fef925820d4bacb ;;
        initial) revision=449ab6cb5966939a5c82ea06f5275921f1d0943f ;;
        grid) revision=e69fef88a9947ffe1d26120578993a230a2e73dd ;;
        certified) revision=b4535d2346550da5bf0fdce3ba6f9b903aceeb9a ;;
        batch) revision=cc5a19bb90e690a3371b2ede22f2beacf42e31f2 ;;
        current) revision=73821db558faee3ea2caa494651bb9b6419bfae3 ;;
        *) printf 'Unknown revision label: %s\n' "$label" >&2; exit 2 ;;
    esac
    git -C "$source_repo" worktree add --detach "$build_root/$label" "$revision"
    (
        cd -- "$build_root/$label"
        export CARGO_TARGET_DIR="$build_root/$label/target"
        cargo build --locked --release -p fluido
        if [[ "$label" == batch || "$label" == current ]]; then
            cp "$bundle_root/split_probe.rs" fluido-regularization/examples/reproduce_split.rs
            cargo build --locked --release -p fluido-regularization --example reproduce_split
        fi
    )
done
