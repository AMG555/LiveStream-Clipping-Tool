#!/bin/sh
# Called by MediaMTX runOnNotReady — notifies the API that a stream went offline.
TMP=$(mktemp)
printf '{"path":"%s"}' "$MTX_PATH" > "$TMP"
wget -qO- \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer dev-node-token" \
  --post-file "$TMP" \
  http://api:8080/v1/media-nodes-internal/5d56f975-12b3-4d8d-9cb6-a596f1d03970/stream-stopped
rm -f "$TMP"
