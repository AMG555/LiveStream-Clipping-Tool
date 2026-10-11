#!/bin/bash
for d in /tmp/clippingtool/r2/org/*/thumbnails/*; do
  c="$(basename "$d")"
  o="$(dirname "$(dirname "$d")")"
  if [ -f "$d/output_thumb.jpg" ] && [ -d "$o/clips/$c" ]; then
    cp -fv "$d/output_thumb.jpg" "$o/clips/$c/output_thumb.jpg"
  fi
done
