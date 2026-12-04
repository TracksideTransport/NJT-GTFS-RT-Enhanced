#!/usr/bin/env bash
# Starts a built image with no NJ Transit credentials and checks that it serves /healthz.
# With no credentials the rail and bus sides are off and no board poller starts, so this makes
# no NJ Transit call and spends no token. Usage: scripts/smoke-image.sh IMAGE [PLATFORM]
set -euo pipefail

image="${1:?usage: scripts/smoke-image.sh IMAGE [PLATFORM]}"
platform="${2:-}"
name="njt-smoke-$$"
platform_args=()
if [ -n "$platform" ]; then
  platform_args=(--platform "$platform")
fi

cleanup() { docker rm -f "$name" >/dev/null 2>&1 || true; }
trap cleanup EXIT

docker run -d --name "$name" "${platform_args[@]}" \
  -e NJT_TOKEN_CACHE=/var/lib/njt-gtfs-rt-enhanced/tokens.json \
  -p 127.0.0.1::8080 "$image" >/dev/null

port="$(docker port "$name" 8080/tcp | head -n1 | sed 's/.*://')"
for _ in $(seq 1 30); do
  if body="$(curl -fsS "http://127.0.0.1:${port}/healthz" 2>/dev/null)"; then
    printf '%s\n' "$body"
    printf '%s' "$body" | grep -q '"ok":true'
    user="$(docker inspect --format '{{.Config.User}}' "$name")"
    test "$user" = "65532:65532"
    printf 'Smoke test passed for %s (user %s).\n' "$image" "$user"
    exit 0
  fi
  if [ "$(docker inspect --format '{{.State.Running}}' "$name")" != "true" ]; then
    break
  fi
  sleep 1
done

printf 'Smoke test failed for %s.\n' "$image" >&2
docker logs "$name" >&2 || true
exit 1
