#!/bin/bash
# Reject build-machine dependencies in both slices of the app.
set -euo pipefail
for arch in arm64 x86_64; do
  libs=$(otool -arch "$arch" -L "$1")
  printf '%s\n' "$libs" | awk '
    /^[[:space:]]/ {
      n++
      if ($1 !~ /^\/(usr\/lib|System\/Library)\//) {
        print "Unexpected runtime dependency: " $0 > "/dev/stderr"
        bad=1
      }
    }
    END { if (!n || bad) exit 1 }'
done
