#!/bin/bash
# Modules are the namespace: a public type does not carry its family's name as a prefix
# (`machine_control::Command`, never `MmcCommand`). Non-test source declares no public type whose
# name starts with a family prefix below followed by a capital, except the rows of
# .github/prefix-allow.txt. A row is `crate Name reason`:
#   - a reason citing the spec keeps a name that is the spec's own term (`MidiChannel`: "MIDI Channel");
#   - the reason `pending` marks a name its crate's round has still to rule on, and only leaves the list.
# A new prefixed name fails, and so does a row whose name no longer exists. No dependencies beyond
# bash, find, grep and awk.
#
#   check-prefixes.sh            check (exit 1 on a finding)
#   check-prefixes.sh --write    print the allow-list rows for today's tree (reasons kept, new ones `pending`)
set -u
cd "$(dirname "$0")/../.." || exit 2
allow=.github/prefix-allow.txt
prefixes='Mmc|Mtc|Msc|Show|Sds|Mts|Pe|Ci|Mpe|Mcm|Smf|Clip|Sysex|SysEx|Ump|Flex|Mds|MixedData|Stream|Universal|Profile|Network|Udp|Jr|Midi|File|Notation|Tuning|Sample|Gm|Gm2|Drawbar|Organ|Rotary|Drum|Articulation|FunctionBlock'

# `crate Name` for every prefixed public type in non-test source.
found() {
    find crates -path '*/src/*' -name '*.rs' -not -path '*/tests/*' -not -name 'tests.rs' \
        -not -name 'testing.rs' -not -path '*/testing/*' -not -path '*/benches/*' | LC_ALL=C sort |
        while IFS= read -r file; do
            crate=${file#crates/}; crate=${crate%%/*}
            grep -oE '^[[:space:]]*pub (struct|enum|trait|type) [A-Z][A-Za-z0-9]*' "$file" |
                awk -v crate="$crate" -v re="^($prefixes)[A-Z]" '{ if ($NF ~ re) print crate, $NF }'
        done | LC_ALL=C sort -u
}

if [ "${1:-}" = --write ]; then
    found | while read -r crate name; do
        row=$(awk -v c="$crate" -v n="$name" '$1 == c && $2 == n' "$allow" 2>/dev/null | head -1)
        if [ -n "$row" ]; then echo "$row"; else echo "$crate $name pending"; fi
    done
    exit 0
fi

status=0
listed=$(awk 'NF && $1 !~ /^#/ { print $1, $2 }' "$allow" | LC_ALL=C sort -u)
new=$(LC_ALL=C comm -23 <(found) <(echo "$listed"))
gone=$(LC_ALL=C comm -13 <(found) <(echo "$listed"))
if [ -n "$new" ]; then
    echo "prefixes: a public type carries its family's name as a prefix; name it inside its module instead:"
    echo "$new" | sed 's/^/  /'
    status=1
fi
if [ -n "$gone" ]; then
    echo "prefixes: these rows name a type that no longer exists; delete them from $allow:"
    echo "$gone" | sed 's/^/  /'
    status=1
fi
[ $status = 0 ] && echo "prefixes: ok ($(echo "$listed" | grep -c .) rows, $(grep -c ' pending$' "$allow") pending)"
exit $status
