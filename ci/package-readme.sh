#!/usr/bin/env bash
# Keep the archive file list stable and make the complete manual usable offline.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
mapfile -t guides < <(grep -oE 'docs/[a-z-]+\.md' README.md)
(( ${#guides[@]} > 0 ))
sed -E '/^<!-- source-only -->$/,/^<!-- \/source-only -->$/d; s@\(docs/([a-z-]+)\.md\)@(#\1)@g' README.md
for guide in "${guides[@]}"; do
    [[ -s $guide ]]
    slug=${guide#docs/}
    printf '\n<a id="%s"></a>\n\n' "${slug%.md}"
    # Only shift headings outside fenced examples.
    awk '/^```/ { code = !code }
        !code && /^#+ / { $0 = "#" $0 }
        !code { gsub(/\]\(\.\.\//, "](") }
        { print }
        END { if (code) exit 1 }' "$guide"
done
