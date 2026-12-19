#!/usr/bin/env bash
# Run against a freshly built image with an isolated Docker-managed volume.
set -euo pipefail
image=${1:-poker-clock}
volume=$(docker volume create)
container=
cleanup() {
  if [[ -n "$container" ]]; then
    docker rm -f "$container" >/dev/null
  fi
  docker volume rm "$volume" >/dev/null
}
trap cleanup EXIT

start_server() {
  container=$(docker run -d -p 127.0.0.1::3000 -v "$volume:/data" "$image" "$@")
  url="http://$(docker port "$container" 3000/tcp)"
  if ! curl -fsS --retry 10 --retry-all-errors --max-time 5 --retry-delay 1 "$url/health"; then
    docker logs "$container"
    exit 1
  fi
}

stop_server() {
  docker rm -f "$container" >/dev/null
  container=
}

register_player() {
  curl -fsS -X POST -H 'Content-Type: application/json' -d "{\"name\":\"$1\"}" "$url/api/players" >/dev/null
}

check_roster() {
  curl -fsS "$url/api/players" | jq -e --argjson expected "$1" '[.players[].name] == $expected'
}

start_server
register_player Saved
stop_server

start_server --ephemeral
check_roster '[]'
register_player Temporary
check_roster '["Temporary"]'
stop_server

start_server --ephemeral
check_roster '[]'
stop_server

start_server
check_roster '["Saved"]'
