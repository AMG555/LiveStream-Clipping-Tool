#!/bin/sh
# Called by MediaMTX runOnReady — notifies the API that a stream went live.
# MediaMTX sets MTX_PATH to the stream path, e.g. "live/<stream_key>".
# We write the JSON to a tmpfile and use --post-file so BusyBox wget never
# sees JSON special characters ({, :, ") as part of its own argument parsing.
TMP=$(mktemp)
printf '{"path":"%s","protocol":"rtmp"}' "$MTX_PATH" > "$TMP"
wget -qO- \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer dev-node-token" \
  --post-file "$TMP" \
  http://api:8080/v1/media-nodes-internal/5d56f975-12b3-4d8d-9cb6-a596f1d03970/stream-started
rm -f "$TMP"
