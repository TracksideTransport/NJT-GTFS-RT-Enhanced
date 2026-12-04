#!/usr/bin/env bash
# Checks the proxy's enriched rail output against the GTFS and GTFS-Realtime specs.
#
# Every input is SYNTHETIC: crates/njt-gtfs-rt-enhanced/tests/spec_conformance.rs
# writes a hand-made upstream zip and feeds through the proxy router against a
# local mock. Nothing here calls NJ Transit.
#
# Steps:
#   1. Fetch the pinned validators into $NJT_SPEC_TOOLS (cached in CI).
#      - MobilityData gtfs-validator, release jar, checked against a SHA-256.
#      - MobilityData gtfs-realtime-validator, built from a pinned commit
#        because the project publishes no release jar.
#   2. Run the spec_conformance writer test with NJT_SPEC_OUTPUT_DIR set.
#      The Rust rule tests in that file run with `cargo test --workspace`.
#   3. Validate gtfs.zip, then the realtime files against it.
#   4. Exit 1 on any ERROR notice. Print warnings without failing.
#
# Needs: bash, curl, git, jq, zip, Java 17+, Maven (only on a cache miss), cargo.
#
# Usage: scripts/validate_spec.sh
# Env:   NJT_SPEC_TOOLS (default target/spec-tools)
#        NJT_SPEC_OUTPUT_DIR (default target/spec)
set -euo pipefail

GTFS_VALIDATOR_VERSION="9.0.1"
GTFS_VALIDATOR_SHA256="59616efa88ea0abe83feb00bc961f925e7ac6ea5629bf5e0ca8a1cc6cc4e2ccb"
RT_VALIDATOR_COMMIT="7041fa3fcaf674bf730e17325c179d329cdff6f2"
# The date the synthetic feeds describe. Pinning it keeps time-based rules,
# such as feed expiration, from changing as the calendar moves.
VALIDATION_DATE="2026-12-03"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tools="${NJT_SPEC_TOOLS:-$root/target/spec-tools}"
out="${NJT_SPEC_OUTPUT_DIR:-$root/target/spec}"
gtfs_jar="$tools/gtfs-validator-$GTFS_VALIDATOR_VERSION-cli.jar"
rt_jar="$tools/gtfs-realtime-validator-lib-$RT_VALIDATOR_COMMIT.jar"
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

fetch_gtfs_validator() {
  if [[ -f "$gtfs_jar" ]] && [[ "$(sha256 "$gtfs_jar")" == "$GTFS_VALIDATOR_SHA256" ]]; then
    return
  fi
  echo "Downloading gtfs-validator $GTFS_VALIDATOR_VERSION"
  mkdir -p "$tools"
  curl -sSfL -o "$gtfs_jar.part" \
    "https://github.com/MobilityData/gtfs-validator/releases/download/v$GTFS_VALIDATOR_VERSION/gtfs-validator-$GTFS_VALIDATOR_VERSION-cli.jar"
  local got
  got="$(sha256 "$gtfs_jar.part")"
  if [[ "$got" != "$GTFS_VALIDATOR_SHA256" ]]; then
    echo "gtfs-validator checksum mismatch: got $got" >&2
    rm -f "$gtfs_jar.part"
    exit 1
  fi
  mv "$gtfs_jar.part" "$gtfs_jar"
}

fetch_rt_validator() {
  if [[ -f "$rt_jar" ]]; then
    return
  fi
  echo "Building gtfs-realtime-validator at $RT_VALIDATOR_COMMIT"
  local src="$tools/gtfs-realtime-validator-src"
  rm -rf "$src"
  mkdir -p "$src"
  git -C "$src" init -q
  git -C "$src" remote add origin https://github.com/MobilityData/gtfs-realtime-validator.git
  git -C "$src" fetch -q --depth 1 origin "$RT_VALIDATOR_COMMIT"
  git -C "$src" checkout -q FETCH_HEAD
  (cd "$src/gtfs-realtime-validator-lib" && mvn -B -q package -DskipTests)
  cp "$src"/gtfs-realtime-validator-lib/target/gtfs-realtime-validator-lib-*-withAllDependencies.jar "$rt_jar"
  rm -rf "$src"
}

fetch_gtfs_validator
fetch_rt_validator

echo "Writing synthetic proxy output to $out"
rm -rf "$out"
NJT_SPEC_OUTPUT_DIR="$out" cargo test -p njt-gtfs-rt-enhanced --test spec_conformance --locked \
  -- --exact writes_outputs_for_the_mobilitydata_validators

status=0

echo
echo "== GTFS schedule: gtfs-validator $GTFS_VALIDATOR_VERSION =="
java -jar "$gtfs_jar" --input "$out/gtfs.zip" --output_base "$out/gtfs-report" \
  --date "$VALIDATION_DATE" --country_code us --skip_validator_update --quiet >/dev/null
report="$out/gtfs-report/report.json"
system_errors="$out/gtfs-report/system_errors.json"
{
  echo "### GTFS schedule (gtfs-validator $GTFS_VALIDATOR_VERSION)"
  echo
  echo "| severity | code | count |"
  echo "| --- | --- | --- |"
  jq -r '.notices[] | "| \(.severity) | \(.code) | \(.totalNotices) |"' "$report"
  echo
} | tee -a "$summary"
if [[ "$(jq '[.notices[] | select(.severity == "ERROR")] | length' "$report")" != "0" ]]; then
  echo "GTFS ERROR notices (samples):" >&2
  jq '.notices[] | select(.severity == "ERROR") | {code, totalNotices, sampleNotices: .sampleNotices[:3]}' "$report" >&2
  status=1
fi
if [[ -f "$system_errors" ]] && [[ "$(jq '.notices | length' "$system_errors")" != "0" ]]; then
  echo "gtfs-validator reported system errors:" >&2
  jq '.notices' "$system_errors" >&2
  status=1
fi

echo
echo "== GTFS-Realtime: gtfs-realtime-validator @ ${RT_VALIDATOR_COMMIT:0:7} =="
# The validator's onebusaway GTFS reader predates Fares v2 and fails on
# areas.txt (it expects an old `wkt` column). Realtime rules only read the
# schedule files, so it gets a copy without the Fares v2 area files.
cp "$out/gtfs.zip" "$out/gtfs-for-realtime.zip"
zip -q -d "$out/gtfs-for-realtime.zip" areas.txt stop_areas.txt
java -jar "$rt_jar" -gtfs "$out/gtfs-for-realtime.zip" -gtfsRealtimePath "$out/realtime" -sort name >"$out/realtime-validator.log" 2>&1 || {
  echo "gtfs-realtime-validator failed:" >&2
  tail -40 "$out/realtime-validator.log" >&2
  exit 1
}
shopt -s nullglob
results=("$out"/realtime/*.results.json)
if [[ ${#results[@]} -eq 0 ]]; then
  echo "gtfs-realtime-validator wrote no results" >&2
  tail -40 "$out/realtime-validator.log" >&2
  exit 1
fi
{
  echo "### GTFS-Realtime (gtfs-realtime-validator @ ${RT_VALIDATOR_COMMIT:0:7})"
  echo
  echo "| file | severity | rule | title | count |"
  echo "| --- | --- | --- | --- | --- |"
  for file in "${results[@]}"; do
    name="$(basename "$file" .results.json)"
    jq -r --arg f "$name" '.[] | "| \($f) | \(.errorMessage.validationRule.severity) | \(.errorMessage.validationRule.errorId) | \(.errorMessage.validationRule.title) | \(.occurrenceList | length) |"' "$file"
  done
  echo
} | tee -a "$summary"
for file in "${results[@]}"; do
  if [[ "$(jq '[.[] | select(.errorMessage.validationRule.severity == "ERROR")] | length' "$file")" != "0" ]]; then
    echo "GTFS-Realtime ERROR in $(basename "$file"):" >&2
    jq '.[] | select(.errorMessage.validationRule.severity == "ERROR") | {rule: .errorMessage.validationRule.errorId, title: .errorMessage.validationRule.title, suffix: .errorMessage.validationRule.occurrenceSuffix, samples: [.occurrenceList[:3][].prefix]}' "$file" >&2
    status=1
  fi
done

if [[ $status -eq 0 ]]; then
  echo "No ERROR notices. Warnings above do not fail the check."
fi
exit $status
