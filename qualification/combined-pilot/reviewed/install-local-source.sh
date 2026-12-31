#!/usr/bin/env bash
# Deploy only the explicitly scoped synthetic pilot. No changes to shared DNS,
# TLS gateways, firewall, SSH configuration, existing containers or app volumes.
set -euo pipefail
umask 077
origin='https://minternet-relay.somniel.com:8443'
name='minternet-relay-synthetic-pilot'
network='minternet-relay-synthetic-pilot-net'
root="$(cd -- "$(dirname -- "$0")/../../.." && pwd)"
if [[ "${1:-}" != '--start' || $# != 1 ]]; then
  printf '%s\n' 'Preflight only. To deploy, provision an independently trusted certificate for minternet-relay.somniel.com and approve public port 8443.'
  command -v docker >/dev/null && docker --version || true
  exit 0
fi
: "${MINTERNET_PILOT_IMAGE:?Provide a verified official Node image repository digest}"
: "${MINTERNET_PILOT_CERT:?Provide the independent fullchain PEM path}"
: "${MINTERNET_PILOT_KEY:?Provide the independent private-key PEM path}"
: "${MINTERNET_PILOT_CONNECTOR_DIGEST:?Provide a 64-character SHA-256 digest}"
: "${MINTERNET_PILOT_DEVICE_DIGEST:?Provide the separate 64-character SHA-256 digest}"
: "${MINTERNET_PILOT_EXPIRES_MS:?Give the absolute expiration epoch in milliseconds}"
[[ "$MINTERNET_PILOT_IMAGE" =~ ^(docker\.io/library/|library/)?node@sha256:[0-9a-f]{64}$ ]]
[[ "$MINTERNET_PILOT_CONNECTOR_DIGEST" =~ ^[0-9a-f]{64}$ && "$MINTERNET_PILOT_DEVICE_DIGEST" =~ ^[0-9a-f]{64}$ && "$MINTERNET_PILOT_CONNECTOR_DIGEST" != "$MINTERNET_PILOT_DEVICE_DIGEST" ]]
[[ "$MINTERNET_PILOT_EXPIRES_MS" =~ ^[0-9]{13}$ ]]
: "${MINTERNET_PILOT_RUN_ID:?Unique pilot run identity required}"
[[ "$MINTERNET_PILOT_RUN_ID" =~ ^[a-f0-9]{32}$ ]]
now="$(date +%s%3N)"; (( MINTERNET_PILOT_EXPIRES_MS > now && MINTERNET_PILOT_EXPIRES_MS <= now + 3600000 ))
[[ "$(hostname)" = vmi3880390 ]] || { echo 'Unexpected VPS; refusing'; exit 1; }
command -v docker >/dev/null; command -v openssl >/dev/null; command -v ss >/dev/null
if docker container inspect "$name" >/dev/null 2>&1 || docker network inspect "$network" >/dev/null 2>&1; then echo 'Existing pilot found; refusing replacement'; exit 1; fi
if ss -H -ltn 'sport = :8443' | grep -q .; then echo 'Port 8443 already occupied; refusing'; exit 1; fi
if [[ "$(getent ahostsv4 minternet-relay.somniel.com | awk '{print $1}' | sort -u)" != '185.176.231.16' ]]; then echo 'Dedicated DNS hostname not verified; refusing'; exit 1; fi
# TLS is app-specific; never copy or touch another app's certificate.
[[ -f "$MINTERNET_PILOT_CERT" && -f "$MINTERNET_PILOT_KEY" ]]
openssl x509 -in "$MINTERNET_PILOT_CERT" -checkhost minternet-relay.somniel.com -noout | grep -q 'does match'
openssl x509 -in "$MINTERNET_PILOT_CERT" -checkend 3600 -noout >/dev/null
cert_pub="$(openssl x509 -in "$MINTERNET_PILOT_CERT" -pubkey -noout | openssl pkey -pubin -outform DER | sha256sum | cut -d' ' -f1)"
key_pub="$(openssl pkey -in "$MINTERNET_PILOT_KEY" -pubout -outform DER | sha256sum | cut -d' ' -f1)"
[[ "$cert_pub" = "$key_pub" ]] || { echo 'TLS key mismatch; refusing'; exit 1; }
# Canonical package is mounted read-only; no Docker socket or other app mounts.
for f in tools/agent-relay/contabo/server.mjs tools/agent-relay/contabo/worker.mjs src/core/agent-connector-contract.cjs src/core/agent-relay-http.cjs src/core/agent-relay-pairing.cjs; do [[ -r "$root/$f" ]]; done
# Dedicated writable staging only. Certificate files must be a dedicated copy.
stage=$(mktemp -d /run/minternet-relay-synthetic-pilot.XXXXXX)
made_network=0; made_container=0
cleanup(){
  if [[ "$(docker container inspect --format '{{index .Config.Labels "minternet.pilot.id"}}' "$name" 2>/dev/null || true)" = "$MINTERNET_PILOT_RUN_ID" ]]; then docker container rm -f "$name" >/dev/null 2>&1 || true; fi
  if [[ "$(docker network inspect --format '{{index .Labels "minternet.pilot.id"}}' "$network" 2>/dev/null || true)" = "$MINTERNET_PILOT_RUN_ID" ]]; then docker network rm "$network" >/dev/null 2>&1 || true; fi
  # This path was created by mktemp above and contains only pilot files.
  rm -f -- "$stage/tls/fullchain.pem" "$stage/tls/privkey.pem" "$stage/code/tools/agent-relay/contabo/server.mjs" "$stage/code/tools/agent-relay/contabo/worker.mjs" "$stage/code/src/core/agent-connector-contract.cjs" "$stage/code/src/core/agent-relay-http.cjs" "$stage/code/src/core/agent-relay-pairing.cjs"
  rmdir "$stage/tls" "$stage/code/tools/agent-relay/contabo" "$stage/code/tools/agent-relay" "$stage/code/tools" "$stage/code/src/core" "$stage/code/src" "$stage/code" "$stage" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
install -d -m 0750 -o root -g 65532 "$stage/tls" "$stage/code" "$stage/code/tools" "$stage/code/tools/agent-relay" "$stage/code/tools/agent-relay/contabo" "$stage/code/src" "$stage/code/src/core"
for f in tools/agent-relay/contabo/server.mjs tools/agent-relay/contabo/worker.mjs src/core/agent-connector-contract.cjs src/core/agent-relay-http.cjs src/core/agent-relay-pairing.cjs; do install -m 0440 -o root -g 65532 "$root/$f" "$stage/code/$f"; done
install -m 0440 -o root -g 65532 "$MINTERNET_PILOT_CERT" "$stage/tls/fullchain.pem"
install -m 0440 -o root -g 65532 "$MINTERNET_PILOT_KEY" "$stage/tls/privkey.pem"
chmod 0710 "$stage"; chgrp 65532 "$stage"
docker pull "$MINTERNET_PILOT_IMAGE" >/dev/null
docker network create --label "minternet.pilot.id=$MINTERNET_PILOT_RUN_ID" "$network" >/dev/null
made_network=1
docker run --rm -d --name "$name" --label "minternet.pilot.id=$MINTERNET_PILOT_RUN_ID" --network "$network" --restart=no --read-only --user 65532:65532 --pids-limit 32 --memory 96m --cpus .25 --cap-drop ALL --security-opt no-new-privileges --log-driver none --publish 8443:8443 --mount "type=bind,src=$stage/code,dst=/pilot,readonly" --mount "type=bind,src=$stage/tls,dst=/tls,readonly" -e PILOT_ORIGIN="$origin" -e PILOT_EXPIRES_MS="$MINTERNET_PILOT_EXPIRES_MS" -e CONNECTOR_DIGEST="$MINTERNET_PILOT_CONNECTOR_DIGEST" -e DEVICE_DIGEST="$MINTERNET_PILOT_DEVICE_DIGEST" -e PILOT_COMBINED_READ_ONLY="${MINTERNET_COMBINED_READ_ONLY:-0}" -e PILOT_LOCAL_FIXTURE="${MINTERNET_PILOT_LOCAL_FIXTURE:-0}" "$MINTERNET_PILOT_IMAGE" node /pilot/tools/agent-relay/contabo/server.mjs >/dev/null
made_container=1
# A valid certificate chain must be trusted with the standard system CA set;
# no insecure TLS flags or proxy configuration changes.
for attempt in 1 2 3 4 5; do
 if curl --fail --silent --show-error --max-time 4 --resolve minternet-relay.somniel.com:8443:127.0.0.1 "$origin/health" | grep -q 'synthetic-pilot'; then echo 'Dedicated local HTTPS health verified.'; break; fi
 if [[ "$attempt" = 5 ]]; then echo 'TLS health failed; cleaning isolated pilot'; exit 1; fi
 sleep 1
done
# Remain foreground until expiry. This is deliberately a temporary pilot.
# The relay itself retires at the absolute deadline even if the shell disconnects.
docker wait "$name" >/dev/null
