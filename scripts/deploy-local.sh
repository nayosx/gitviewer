#!/usr/bin/env bash
# macOS local deployment. The Python helper never closes a running application.
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec python3 "$SCRIPT_DIR/deploy_local.py" "$@"
