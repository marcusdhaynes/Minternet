#!/usr/bin/env bash
# Qualify the actual desktop executable distributed in the Debian archive.
# Tauri's bundler can transform/select its binary; never substitute the
# unbundled build binary for the extracted, version-verified candidate.
set -euo pipefail
[[ "${RUNNER_ENVIRONMENT:-}" = github-hosted ]] || { echo "Hosted runner only" >&2; exit 1; }
[[ "$#" = 2 ]] || { echo "Usage: package.deb unbundled-binary" >&2; exit 1; }
package=$(realpath "$1")
source=$(realpath "$2")
[[ -f "$package" && -x "$source" ]] || { echo "Missing package or build executable" >&2; exit 1; }
[[ "$(dpkg-deb -f "$package" Package)" = minternet ]] || { echo "Unexpected package identity" >&2; exit 1; }
[[ "$(dpkg-deb -f "$package" Architecture)" = amd64 ]] || { echo "Unexpected package architecture" >&2; exit 1; }
package_hash=$(sha256sum "$package" | cut -d' ' -f1)
work=$(mktemp -d "$RUNNER_TEMP/minternet-tor-deb.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
unpack="$work/unpacked"
mkdir -p "$unpack"
dpkg-deb -x "$package" "$unpack"
# The same desktop launcher the user runs selects the packaged binary.
mapfile -t launchers < <(find "$unpack/usr/share/applications" -maxdepth 1 -type f -name '*.desktop' -print)
[[ "${#launchers[@]}" = 1 ]] || { echo "Expected exactly one desktop launcher, got ${#launchers[@]}" >&2; exit 1; }
launcher="${launchers[0]}"
grep -Fxq 'Name=Minternet' "$launcher" || { echo "Unexpected launcher identity" >&2; exit 1; }
exec_line=$(sed -n 's/^Exec=//p' "$launcher")
# Permit precisely the normal first-party executable and desktop field codes.
[[ "$exec_line" =~ ^(/usr/bin/)?(minternet_native|minternet-native|[Mm]internet)([[:space:]]+%[FfUu])?$ ]] ||
  { echo "Unexpected desktop launcher command" >&2; exit 1; }
name="${BASH_REMATCH[2]}"
candidate="$unpack/usr/bin/$name"
[[ -f "$candidate" && ! -L "$candidate" && -x "$candidate" ]] || { echo "Desktop launcher executable missing or not executable: $name" >&2; exit 1; }
file -b "$candidate" | grep -Eq '^ELF 64-bit LSB .*x86-64' || { echo "Packaged launcher is not the expected ELF executable" >&2; exit 1; }
candidate_hash=$(sha256sum "$candidate" | cut -d' ' -f1)
source_hash=$(sha256sum "$source" | cut -d' ' -f1)
printf 'Package SHA256: %s\nExtracted launcher: %s\nLauncher SHA256: %s\nUnbundled build SHA256: %s\n' "$package_hash" "$name" "$candidate_hash" "$source_hash"
if [[ "$candidate_hash" != "$source_hash" ]]; then
  echo "Bundled bytes differ; qualifying the exact extracted executable, not the unbundled source."
fi
# Require the executable to report this exact source build/run embedded during
# compilation, independent of packaging byte transformations.
configured_version=$(node -p "require('./src-tauri/tauri.conf.json').version")
expected="$configured_version-build.$GITHUB_RUN_NUMBER-g${GITHUB_SHA:0:8}"
[[ "$(dpkg-deb -f "$package" Version)" = "$configured_version" ]] || { echo "Unexpected Debian version" >&2; exit 1; }
mkdir "$work/tmp"
TMPDIR="$work/tmp" "$candidate" --minternet-build-version-smoke &
pid=$!
wait "$pid"
marker="$work/tmp/minternet-version-$pid.txt"
[[ -f "$marker" ]] || { echo "Packaged launcher did not report embedded build identity" >&2; exit 1; }
[[ "$(cat "$marker")" = "$expected" ]] || { echo "Packaged launcher source/build identity mismatch" >&2; exit 1; }
# The actual, exact package executable must pass every original Tor check.
# Do not use the unbundled executable or any simulated probe.
bash ../../scripts/tor-webview-qualified.sh "$candidate"
bash ../../scripts/tor-boundary-qualified.sh "$candidate"
[[ "$(sha256sum "$candidate" | cut -d' ' -f1)" = "$candidate_hash" ]] || { echo "Qualified launcher changed" >&2; exit 1; }
[[ "$(sha256sum "$package" | cut -d' ' -f1)" = "$package_hash" ]] || { echo "Qualified archive changed" >&2; exit 1; }
printf 'PASS: exact Debian archive %s and extracted launcher %s passed native Tor renderer qualification.\n' "$package_hash" "$candidate_hash" >> "$GITHUB_STEP_SUMMARY"
