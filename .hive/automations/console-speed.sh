#!/bin/sh
# A check: the console's slowest lists answer in time.
#
# It asks the hub on this machine for the lists a person waits for, three
# times each, takes the median of each and prints one number: the sum of the
# medians in milliseconds. Red when one list's median is over its budget.
# It only reads. A machine with no hub answering stays green.
#
#   HIVE_SPEED_HUB        the hub's address (default http://127.0.0.1:8765)
#   HIVE_SPEED_BUDGET_MS  the budget of one list (default 3000)
hub=${HIVE_SPEED_HUB:-http://127.0.0.1:8765}
budget=${HIVE_SPEED_BUDGET_MS:-3000}
total=0
red=0
for path in chat automations reports tasks org; do
    times=
    for _ in 1 2 3; do
        t=$(curl -sf -o /dev/null -m 60 -w '%{time_total}' -H "Origin: $hub" "$hub/api/v1/$path")
        code=$?
        if [ "$code" -eq 7 ]; then
            echo "no hub answers at $hub; nothing measured" >&2
            exit 0
        fi
        if [ "$code" -ne 0 ]; then
            echo "FAILED /api/v1/$path: curl exit $code" >&2
            exit 1
        fi
        times="$times $t"
    done
    ms=$(printf '%s\n' $times | sort -n | awk 'NR == 2 { printf "%d", $1 * 1000 }')
    echo "/api/v1/$path ${ms} ms" >&2
    total=$((total + ms))
    if [ "$ms" -gt "$budget" ]; then
        echo "FAILED /api/v1/$path: ${ms} ms is over the budget of $budget ms" >&2
        red=1
    fi
done
echo "$total"
exit "$red"
