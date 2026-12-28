#!/usr/bin/env bash
# Downloads into a directory the screenshots CI rendered on main for a commit, or for its nearest
# ancestor that has any: screenshots.yml skips commits that can't change a picture.
# Usage: main_screenshots.sh <commit, tag or branch> <directory> [minutes to wait for a running render]
set -euo pipefail

repo="repos/$GITHUB_REPOSITORY"
dir=$2
deadline=$((SECONDS + ${3:-0} * 60))
commits=$(gh api "$repo/commits?sha=$1&per_page=30" --jq '.[].sha')

nearest() {
  local commit run
  for commit in $commits; do
    # An API error reads as still rendering, so it can't pass off an older commit's pictures.
    run=$(gh api "$repo/actions/workflows/screenshots.yml/runs?head_sha=$commit&event=push" \
      --jq '.workflow_runs[0] // empty | "\(.conclusion // "running") \(.id)"') || run=running
    case "$run" in
      "success "*) echo "$run $commit"; return ;;
      running*) if ((SECONDS < deadline)); then echo running; return; fi ;;
      "" | "skipped "*) ;;
      *) echo "::warning::the screenshots run for $commit ended in ${run% *}; looking further back" >&2 ;;
    esac
  done
}

while found=$(nearest) && [ "$found" = running ]; do sleep 10; done
[ -n "$found" ] || { echo "::warning::no screenshots for $1's last 30 commits"; exit 1; }
read -r _ id commit <<< "$found"
tmp=$(mktemp -d)
gh run download "$id" -R "$GITHUB_REPOSITORY" --pattern 'screenshots*' --dir "$tmp"
mkdir -p "$dir"
find "$tmp" -name '*.png' -exec cp -t "$dir" {} +
echo "$(find "$dir" -name '*.png' | wc -l) screenshots of $commit"
