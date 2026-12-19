#!/bin/sh
set -eu
f=$1
grep -q '^  service do' "$f" && { echo "service block already present" >&2; exit 1; }
[ "$(tail -n1 "$f")" = "end" ] || { echo "unexpected formula tail" >&2; exit 1; }
tmp=$(mktemp)
sed '$d' "$f" > "$tmp"
cat >> "$tmp" <<'RB'

  service do
    run [opt_bin/"hippocampus", "serve"]
    keep_alive successful_exit: false
    log_path var/"log/hippocampus.log"
    error_log_path var/"log/hippocampus.log"
  end
end
RB
cat "$tmp" > "$f" && rm -f "$tmp"
