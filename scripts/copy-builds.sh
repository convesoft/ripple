#!/usr/bin/env bash
# Copies the debug build of the main checkout into this worktree, so that Cargo compiles only the
# crates of the workspace here. `dev setup` runs it and names the main checkout. Does nothing if this
# worktree has a debug build, if the main checkout has none or Cargo builds there, or if the copy
# fails: Cargo then builds everything here. The file system shares the disk blocks where it can.
set -euo pipefail

# Without Git, as in an extracted archive, there is no main checkout.
here=$(git rev-parse --show-toplevel 2>/dev/null) || exit 0
main=${DEV_MAIN_CHECKOUT:-}
from=$main/target/debug
note() { echo "copy-builds: $*" >&2; }

if [[ -z $main || $main == "$here" || -e $here/target/debug ]]; then exit 0; fi
if [[ ! -e $from/.cargo-build-lock ]]; then
    note "$main has no debug build to copy"
    exit 0
fi
# Cargo's own lock, held until the script ends: a build in progress has half-written files.
if ! exec {lock}<"$from/.cargo-build-lock" || ! flock --shared --nonblock "$lock"; then
    note "Cargo builds in $main, so nothing was copied"
    exit 0
fi
# Through a copied link, builds here would write into the build of the main checkout. Cargo makes none.
if ! links=$(find "$from" -type l -print -quit) || [[ -n $links ]]; then
    note "$from has symbolic links or cannot be read, so nothing was copied"
    exit 0
fi

new=''
# A copied folder can be read-only, which would stop `rm`.
trap '[[ -z $new ]] || { chmod -R u+rwX "$new"; rm -rf "$new"; } || true' EXIT
copy() {
    mkdir -p "$here/target" && new=$(mktemp -d "$here/target/copy.XXXXXX") || return 1
    cp -a --reflink=auto "$from" "$new/debug" || return 1
    # Cargo compares times and not content. Sources that are older than the copied build would count
    # as built, although the main checkout can hold other code.
    git -C "$here" ls-files -z --cached --others --exclude-standard | (cd "$here" && xargs -0 touch -c --) || return 1
    # Fails if a build has started here since.
    mv -T "$new/debug" "$here/target/debug"
}
if copy; then
    note "copied the build of $main"
else
    note "cannot copy the build of $main"
fi
