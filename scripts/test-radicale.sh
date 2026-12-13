#!/usr/bin/env bash
# Run the live CalDAV round-trip test against a throwaway Radicale server.
# Needs `uv` (https://docs.astral.sh/uv/) to fetch Radicale. Data lives in a temp dir
# that is removed afterwards.
set -euo pipefail

port="${RADICALE_PORT:-5232}"
dir="$(mktemp -d)"
cat > "$dir/config" <<EOF
[server]
hosts = 127.0.0.1:$port
[auth]
type = none
[storage]
filesystem_folder = $dir/collections
[logging]
level = warning
EOF

uvx --from radicale radicale --config "$dir/config" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$dir"' EXIT

for _ in $(seq 100); do
  curl -s -o /dev/null "http://127.0.0.1:$port/" && break
  sleep 0.2
done

export ICEDCAL_TEST_CALDAV_URL="http://127.0.0.1:$port/"
cargo test -p icedcal-core --test caldav_live -- --nocapture "$@"
# The window's sync, through its store, against the same server.
cargo test -p icedcal-app sync::live -- --nocapture "$@"
