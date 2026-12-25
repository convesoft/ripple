#!/usr/bin/env bash
# Validates the Mara project and the zban tracker with the releases that `package.json` pins.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
pnpm exec mara project validate
pnpm exec zban check
