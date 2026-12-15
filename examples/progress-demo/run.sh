#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 TII (SSRC) and the Ghaf contributors
# SPDX-License-Identifier: Apache-2.0
#
# The shipped layout on a workstation, with Clear's job and its status socket
# replaced by harmless stand-ins. Everything the kiosk does is the real path.
#
#   nix build .#ghaf-sfo-kiosk
#   nix develop --command examples/progress-demo/run.sh
#
# Then Transfer -> Clear -> Yes. See fake-givc.sh for DEMO_FAIL / DEMO_SILENT.
# KIOSK_LAUNCH replaces the nested compositor, for a headless run.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
port=${DEMO_PORT:-19957}

work=$(mktemp -d)
python3 "$here/status-server.py" "$work" "$port" &
server=$!
trap 'kill "$server" 2>/dev/null; rm -rf "$work"' EXIT

jq --arg givc "$here/fake-givc.sh" --argjson port "$port" '
  .buttons |= map(
    if .id == "clear" then
      .progress.host = "127.0.0.1" | .progress.port = $port | .action.givc_cli = [$givc]
    else . end)' "$repo/examples/sfo.json" >"$work/config.json"

export DEMO_STATUS_DIR=$work
kiosk=${KIOSK_BIN:-$repo/result/bin/ghaf-sfo-kiosk}
if [ -n "${KIOSK_LAUNCH:-}" ]; then
	$KIOSK_LAUNCH "$kiosk" --config "$work/config.json"
else
	COSMIC_BACKEND=winit cosmic-comp "$kiosk" --config "$work/config.json"
fi
