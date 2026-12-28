#!/usr/bin/env bash
# Disposable actual native Linux WebKitGTK profile isolation test.
set -euo pipefail
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
[[ "$#" = 1 && -x "$1" ]]
exe=$(realpath "$1")
export XDG_DATA_HOME="$RUNNER_TEMP/minternet-boundary-data-$$"
export XDG_CACHE_HOME="$RUNNER_TEMP/minternet-boundary-cache-$$"
export XDG_CONFIG_HOME="$RUNNER_TEMP/minternet-boundary-config-$$"
mkdir -p "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME"
timeout 630s xvfb-run -a bash -euc '
  "$1" --minternet-tor-boundary-smoke > "$RUNNER_TEMP/tor-boundary-linux.log" 2>&1 &
  pid=$!
  passed="/tmp/minternet-tor-boundary-$pid.ok"; failed="/tmp/minternet-tor-boundary-$pid.failed"
  trap "kill $pid 2>/dev/null || true; rm -f $passed $failed" EXIT
  for i in $(seq 1 600); do
    if test -f "$failed"; then cat "$failed"; exit 1; fi
    if test -f "$passed"; then
      grep -F "PASS: real native Tor tabs isolated cookie/localStorage/sessionStorage" "$passed"
      grep -F "explicit fresh-site and address-bar routes; new identity reset; ordinary profile unchanged" "$passed"
      cat "$passed" >> "$GITHUB_STEP_SUMMARY"; exit 0
    fi
    kill -0 "$pid" 2>/dev/null || { tail -n 30 "$RUNNER_TEMP/tor-boundary-linux.log"; exit 1; }
    sleep 1
  done
  echo "Tor boundary fixture timed out"; tail -n 30 "$RUNNER_TEMP/tor-boundary-linux.log"; exit 1
' _ "$exe"
