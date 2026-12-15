#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
# SPDX-License-Identifier: Apache-2.0
#
# Bench stand-in for `givc-cli start service … sfo-clear.service`: deletes
# nothing, and reports the way the real job does. Its arguments are ignored.
#
#   DEMO_FAIL=1     stop half way and report a failure
#   DEMO_SILENT=1   start and never report, to see "Unknown"
set -euo pipefail

dir=${DEMO_STATUS_DIR:?set by run.sh}
run=$(</proc/sys/kernel/random/uuid)
total=160

# say <state> <percent|-> <text>: one line, replaced whole.
say() {
	printf '%s %s %s %s\n' "$run" "$1" "$2" "$3" >"$dir/.clear.tmp"
	mv -f "$dir/.clear.tmp" "$dir/clear"
}

[ "${DEMO_SILENT:-0}" = 1 ] && exit 0

# As GIVC does: return once the job is queued, and let it run on.
(
	say running - "Checking mission files…"
	sleep 1
	for handled in 8 40 72 96 128 152 160; do
		say running $((handled * 100 / total)) "Removing mission files ($handled of $total)"
		sleep "${DEMO_STEP_SECONDS:-1}"
		if [ "${DEMO_FAIL:-0}" = 1 ] && [ "$handled" -ge 96 ]; then
			say failed 60 "Some files could not be removed"
			exit 0
		fi
	done
	say "done" 100 "Removed $total items"
) </dev/null >/dev/null 2>&1 &
