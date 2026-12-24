#!/usr/bin/env bash
# Validates the Mara project and the zban tracker. The lean template in `.mara/` needs a Mara newer
# than the release 0.4.1-rc.2, so this takes `$MARA`, then a local build of Mara's `main` where one
# is installed, and only then the `mara` on `PATH` (rpl-ak9ged).
set -euo pipefail

mara=${MARA:-}
if [[ -z $mara ]]; then
    mara=$HOME/.local/share/mara-main/bin/mara
    [[ -x $mara ]] || mara=mara
fi
"$mara" project validate
zban check
