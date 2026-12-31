#!/usr/bin/env bash
# Runs only on the approved VPS, with a dedicated ACME certificate volume.
# The service is synthetic-only (no real browser/session or personal data).
set -euo pipefail
umask 077
[[ $(id -u) = 0 && $(hostname) = vmi3880390 ]] || { echo 'Wrong host or user; refusing'; exit 1; }
[[ $# = 2 && $1 =~ ^[0-9a-f]{64}$ && $2 =~ ^[0-9a-f]{64}$ && $1 != "$2" ]] || { echo 'Supply only the synthetic connector SHA-256 digest'; exit 1; }
connector_digest="$1"
image='node@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202'
unit='minternet-relay-synthetic-pilot'
volume='minternet-relay-certificates'
root="$(cd -- "$(dirname -- "$0")/../.." && pwd)"
[[ "$root" == /run/minternet-combined-package.* && -d "$root" ]] || { echo 'Unexpected isolated package directory'; exit 1; }
run_id="$(openssl rand -hex 16)"
[[ "$run_id" =~ ^[a-f0-9]{32}$ ]]
if systemctl is-active --quiet "$unit.service" || docker container inspect "$unit" >/dev/null 2>&1; then echo 'Pilot already running; refusing replacement'; exit 1; fi
docker volume inspect "$volume" >/dev/null || { echo 'Dedicated ACME certificate volume missing'; exit 1; }
[[ "$(getent ahostsv4 minternet-relay.somniel.com | awk '{print $1}' | sort -u)" = 185.176.231.16 ]] || { echo 'Dedicated DNS hostname does not yet resolve to the VPS'; exit 1; }
if ss -H -ltn 'sport = :8443' | grep -q .; then echo 'Dedicated port occupied; refusing'; exit 1; fi
# Keep the certbot account key and all other volume files out of the relay.
# A short-lived, networkless, official image copies only the requested cert/key.
cert_stage=$(mktemp -d /run/minternet-relay-cert.XXXXXX)
service_owns_stage=0
cleanup_unowned_stage(){
  if ((service_owns_stage==0)); then
    rm -f -- "$cert_stage/fullchain.pem" "$cert_stage/privkey.pem" "$cert_stage/cleanup-run.sh"
    rmdir "$cert_stage" 2>/dev/null || true
  fi
}
trap cleanup_unowned_stage EXIT
docker pull "$image" >/dev/null
if ! docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges --user 0:0 --mount "type=volume,source=$volume,target=/le,readonly" --mount "type=bind,source=$cert_stage,target=/copy" "$image" sh -euc 'umask 077; cp -L /le/live/minternet-relay.somniel.com/fullchain.pem /copy/fullchain.pem; cp -L /le/live/minternet-relay.somniel.com/privkey.pem /copy/privkey.pem'; then rm -f -- "$cert_stage/fullchain.pem" "$cert_stage/privkey.pem"; rmdir "$cert_stage"; echo 'Dedicated certificate not available yet'; exit 1; fi
# Bind cleanup paths before the wrapper trap. Never read shared mounts or
# remove a path that was not created by this exact temporary package.
cat > "$cert_stage/cleanup-run.sh" <<'SH'
#!/bin/bash
set -euo pipefail
cert_stage="$1"; package_root="$2"
[[ "$cert_stage" == /run/minternet-relay-cert.* && "$package_root" == /run/minternet-combined-package.* ]] || exit 1
cleanup(){
  rm -f -- "$cert_stage/fullchain.pem" "$cert_stage/privkey.pem" "$cert_stage/cleanup-run.sh"
  rmdir "$cert_stage" 2>/dev/null || true
  rm -rf -- "$package_root"
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
/bin/bash "$package_root/tools/agent-relay/contabo/install-local.sh" --start
SH
chmod 0700 "$cert_stage/cleanup-run.sh"
expires=$(( $(date +%s%3N) + 2700000 ))
device_digest="$2"
[[ "$device_digest" != "$connector_digest" ]]
if ! systemd-run --quiet --unit "$unit" --collect --property=RuntimeMaxSec=2800 --setenv="MINTERNET_PILOT_IMAGE=$image" --setenv="MINTERNET_PILOT_CERT=$cert_stage/fullchain.pem" --setenv="MINTERNET_PILOT_KEY=$cert_stage/privkey.pem" --setenv="MINTERNET_PILOT_CONNECTOR_DIGEST=$connector_digest" --setenv="MINTERNET_PILOT_DEVICE_DIGEST=$device_digest" --setenv="MINTERNET_PILOT_EXPIRES_MS=$expires" --setenv="MINTERNET_PILOT_RUN_ID=$run_id" --setenv="MINTERNET_PILOT_LOCAL_FIXTURE=0" --setenv="MINTERNET_COMBINED_READ_ONLY=1" /bin/bash "$cert_stage/cleanup-run.sh" "$cert_stage" "$root"; then
  rm -f -- "$cert_stage/fullchain.pem" "$cert_stage/privkey.pem" "$cert_stage/cleanup-run.sh"
  rmdir "$cert_stage" 2>/dev/null || true
  exit 1
fi
service_owns_stage=1
# HTTPS is verified without changing host firewall, TLS gateway, or other apps.
for attempt in $(seq 1 25); do
  if curl --fail --silent --max-time 3 --resolve minternet-relay.somniel.com:8443:127.0.0.1 https://minternet-relay.somniel.com:8443/health | grep -q 'synthetic-pilot'; then printf 'RELAY_READY expires_epoch_ms=%s\n' "$expires"; exit 0; fi
  if ! systemctl is-active --quiet "$unit.service"; then echo 'Pilot service stopped; inspect only the named unit'; exit 1; fi
  sleep 1
done
echo 'Dedicated HTTPS probe did not pass; stopping only the pilot unit'; systemctl stop "$unit.service"; exit 1
