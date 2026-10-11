#!/bin/sh
set -e
for f in $(ls /tmp/migrations/*.sql | sort); do
  echo "Applying $f..."
  psql -U clippingtool -d clippingtool -v ON_ERROR_STOP=1 -f "$f"
done
echo "All migrations applied successfully."
