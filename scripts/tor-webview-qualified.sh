#!/usr/bin/env bash
# Disposable hosted Linux runner only; test an exact candidate executable.
set -euo pipefail
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
[[ "$#" = 1 && -x "$1" ]]
exe=$(realpath "$1")
export XDG_DATA_HOME="$RUNNER_TEMP/minternet-tor-linux-data-$$"
export XDG_CACHE_HOME="$RUNNER_TEMP/minternet-tor-linux-cache-$$"
export XDG_CONFIG_HOME="$RUNNER_TEMP/minternet-tor-linux-config-$$"
mkdir -p "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME"
timeout 330s xvfb-run -a bash -euc '
  "$1" --minternet-tor-browser-smoke > "$RUNNER_TEMP/tor-linux-webview.log" 2>&1 &
  pid=$!
  passed="/tmp/minternet-tor-browser-$pid.ok"; failed="/tmp/minternet-tor-browser-$pid.failed"
  trap "kill $pid 2>/dev/null || true; rm -f $passed $failed" EXIT
  for i in $(seq 1 300); do
    if test -f "$failed"; then cat "$failed"; exit 1; fi
    if test -f "$passed"; then
      grep -F "PASS: real WebKitGTK Tor exit confirmed" "$passed"
      grep -F "synthetic loopback canary observed zero connections" "$passed"
      grep -F "disconnected renderer rejected fresh fetch and zero canary connections; explicit reconnect authenticated Tor exit" "$passed"
      exit 0
    fi
    kill -0 "$pid" 2>/dev/null || { tail -n 30 "$RUNNER_TEMP/tor-linux-webview.log"; exit 1; }
    sleep 1
  done
  echo "Native WebKitGTK did not qualify"; tail -n 30 "$RUNNER_TEMP/tor-linux-webview.log"; exit 1
' _ "$exe"
