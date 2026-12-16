set -euo pipefail
for input in "$W"/extra/*; do
    "$W/peer" "$W/desc" "$input" 0
    for role in base final; do
        "$W/$role/time" "$input" check
        "$W/$role/count" "$input" check
        printf '%s %s ' "${input##*/}" "$role"
        "$W/$role/count" "$input" write 4
    done
done
