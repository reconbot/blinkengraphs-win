#!/usr/bin/env bash
# The icon comes from this repo's `spec` submodule, the rules and defaults from the one
# blinkengraphs-rs pins; both must be the same release (ADR 0053).
set -euo pipefail
manifest=$(cargo metadata --locked --format-version 1 | jq -r '.packages[] | select(.name == "model") | .manifest_path')
shared=$(git -C "$(dirname "$manifest")/../.." rev-parse HEAD:spec)
ours=$(git rev-parse HEAD:spec)
if [ "$shared" != "$ours" ]; then
  echo "::error::spec is at $ours here and $shared in blinkengraphs-rs"
  exit 1
fi
echo "spec $ours"
