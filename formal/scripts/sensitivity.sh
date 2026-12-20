#!/usr/bin/env bash
# Sensitivity: the bug finder must report a confirmed finding on builds known to be
# wrong. Builds each seeded mutation of HEAD (formal/mutations/*.patch) and the
# pre-fix revision d7baa17 (open error sets, fixed in 7ace049), runs a small bounded
# search against each, and fails when one of them comes out clean.
#
#   formal/scripts/sensitivity.sh [NAME...]     e.g. m1 m4 prefix; default: all
#
# Each build is a full `cargo build` of the CLI (minutes on a cold cache).
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"
mkdir -p out
scenario_of() { case "$1" in m4*|m5*|prefix) echo open ;; *) echo closed ;; esac; }
# What each wrong build must produce. m3 (ranges compared by their lower bound only)
# cannot make the checker accept an uncovered value, because integer columns are split
# into pieces before `covers` is asked; it shows as arms wrongly called unreachable.
# m6 is a runtime bug: the checker is right and the runtime picks another arm.
kind_of() { case "$1" in m3*) echo precision ;; m6*) echo runtime ;; *) echo soundness ;; esac; }
names=("$@")
if [ ${#names[@]} -eq 0 ]; then
  names=(prefix)
  for p in mutations/*.patch; do names+=("$(basename "$p" .patch | cut -d- -f1)"); done
fi
failed=0
for n in "${names[@]}"; do
  if [ "$n" = prefix ]; then
    build=(scripts/build-rev.sh d7baa17)
  else
    build=(scripts/build-rev.sh HEAD mutations/"$n"-*.patch)
  fi
  if ! bin="$("${build[@]}")"; then
    echo "$n: BUILD FAILED (not tested)"
    failed=1
    continue
  fi
  if uv run python -m telos_formal run --telos "$bin" --scenario "$(scenario_of "$n")" \
      --max-arms 2 --samples 300 --quiet --expect-findings "$(kind_of "$n")" --label "$n" --out "out/sens-$n" \
      > "out/sens-$n.log" 2>&1; then
    echo "$n: detected ($(grep -c . "out/sens-$n/findings.jsonl") cases with findings)"
  else
    echo "$n: NOT detected, see formal/out/sens-$n.log"
    failed=1
  fi
done
exit $failed
