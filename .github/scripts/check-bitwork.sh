#!/bin/bash
# MIDI bit work belongs to tutti-ump. Outside it, non-test source has no shift (`<<`, `>>`),
# no mask (`& 0x..`, `| 0x..`) and no `as u8`/`as u16`/`as u32` cast, except in the files of
# .github/bitwork-allow.txt. A row is `path count reason`; the count is the file's sites and
# only goes down: more sites fail with their lines, fewer fail until the row is lowered, and
# a file whose count reaches 0 loses its row. No dependencies beyond bash, find and awk.
#
#   check-bitwork.sh            check (exit 1 on a finding)
#   check-bitwork.sh --write    print the allow-list rows for today's tree (reasons kept)
set -u
cd "$(dirname "$0")/../.." || exit 2
allow=.github/bitwork-allow.txt

# `path:line:text` for every site in the non-test source of every crate but tutti-ump.
sites() {
    find crates -path '*/src/*' -name '*.rs' -not -path 'crates/tutti-ump/*' \
        -not -path '*/tests/*' -not -path '*/benches/*' -not -name 'tests.rs' -not -name 'test_*.rs' |
        LC_ALL=C sort | while IFS= read -r file; do
            awk -v file="$file" '
            function strip(s) {
                gsub(/\\./, "", s)             # escapes inside literals
                gsub(/"[^"]*"/, "\"\"", s)     # string literals
                sub(/\/\/.*/, "", s)           # line comments
                return s
            }
            # A test module is skipped: `mod tests;` is its own file, an inline `mod tests { .. }`
            # is skipped to its closing brace. The rest of the file is still read.
            skip {
                depth += gsub(/\{/, "{") - gsub(/\}/, "}")
                if (depth <= 0) skip = 0
                next
            }
            /^[ \t]*#\[cfg\(test\)\]/ { pending = 1; next }
            pending {
                pending = 0
                if ($0 ~ /^[ \t]*(pub(\([a-z]+\))? )?mod [A-Za-z_0-9]+[ \t]*;/) next
                if ($0 ~ /^[ \t]*(pub(\([a-z]+\))? )?mod /) {
                    depth = gsub(/\{/, "{") - gsub(/\}/, "}")
                    skip = depth > 0
                    next
                }
            }
            {
                line = strip($0)
                if (line ~ /^[ \t]*(\*|\/\*)/) next
                # `a | 0x1 | 0x2` in a pattern is no mask.
                pattern = line ~ /=>|matches!|\.\.=/
                if (line ~ / (<<|>>)=? / || (!pattern && line ~ /[&|]=? 0[xb][0-9a-fA-F_]/) ||
                    line ~ /[ (]as u(8|16|32)([^0-9a-z_]|$)/)
                    print file ":" NR ":" $0
            }' "$file"
        done
}

found=$(sites)

if [ "${1:-}" = "--write" ]; then
    printf '%s\n' "$found" | awk -F: 'NF > 1 { n[$1]++ } END { for (f in n) print f, n[f] }' | LC_ALL=C sort |
        while read -r file count; do
            reason=$(awk -v f="$file" '$1 == f { $1 = ""; $2 = ""; sub(/^ +/, ""); print; exit }' "$allow" 2>/dev/null)
            echo "$file $count ${reason:-TODO reason}"
        done
    exit 0
fi

status=0
declare -A allowed=()
if [ -f "$allow" ]; then
    while read -r file count reason; do
        case "$file" in '' | '#'*) continue ;; esac
        allowed[$file]=$count
        if [ -z "$reason" ]; then
            echo "$allow: $file has no reason"
            status=1
        fi
    done <"$allow"
fi

declare -A seen=()
while IFS= read -r site; do
    [ -n "$site" ] || continue
    file=${site%%:*}
    seen[$file]=$((${seen[$file]:-0} + 1))
done <<<"$found"

for file in "${!seen[@]}"; do
    have=${seen[$file]}
    want=${allowed[$file]:-0}
    if [ "$have" -gt "$want" ]; then
        echo "MIDI bit work outside tutti-ump: $file has $have sites, allowed $want:"
        printf '%s\n' "$found" | awk -v f="$file" -F: '$1 == f { print "  " $0 }'
        status=1
    elif [ "$have" -lt "$want" ]; then
        echo "$allow: $file has $have sites, row says $want: lower the row"
        status=1
    fi
done
for file in "${!allowed[@]}"; do
    if [ -z "${seen[$file]:-}" ]; then
        echo "$allow: $file has no sites left: delete its row"
        status=1
    fi
done
if [ "$status" -eq 0 ]; then
    echo "bitwork: ok (${#allowed[@]} allowed files)"
fi
exit "$status"
