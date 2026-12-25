#!/bin/sh
set -eu
old="$1"
new="$2"
while kill -0 {PID} 2>/dev/null; do sleep 0.5; done
if ! mv "$new" "$old"; then
    exit 1
fi
chmod +x "$old"
rm -f "$0"
rmdir "$(dirname "$0")" 2>/dev/null || true
exec "$old"
