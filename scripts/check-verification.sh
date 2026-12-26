#!/usr/bin/env bash
# Fails when a test in source did not run and pass, or when a change lost a check that its base had.
#
# Only `pnpm run checks` calls this. It removes the test reports, runs the tests without the Nx cache,
# which would restore an earlier report, and stops when they fail. So a report that exists here is
# from this run. A report cannot replace that exit status: Vitest leaves an error that no test caught
# out of its own.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
nextest_report=target/nx-rust/junit/cargo-ripple.xml
vitest_report=target/node-test/ripple.json

case "${TMPDIR:-/tmp}" in
  /tmp | /tmp/*) usable= ;;
  *) usable=$([[ -d $TMPDIR && -w $TMPDIR ]] && echo yes || true) ;;
esac
if [[ -z $usable ]]; then
  export TMPDIR="$HOME/.tmp"
  mkdir -p -m 700 "$TMPDIR"
fi
scratch=
cleanup() {
  trap '' INT TERM
  [[ -n $scratch ]] || return 0
  # Git also lists a worktree whose creation failed halfway. The second --force removes a locked one.
  if git worktree list --porcelain | grep -Fx "worktree $scratch/base" >/dev/null; then
    git worktree remove --force --force "$scratch/base" ||
      echo "warning: run \`git worktree remove --force --force $scratch/base\`" >&2
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
# With a trap of its own, a signal waits until the running command has ended. Without one, Bash would
# clean up at once, while Git may still be writing the worktree.
trap 'exit 130' INT
trap 'exit 143' TERM
# Git lists worktrees by their physical path.
scratch=$(mktemp -d "$(realpath "$TMPDIR")/agent.XXXXXXXX")

candidate=$(git rev-parse HEAD)
if [[ -n $(git status --porcelain) ]]; then
  candidate+=-with-local-edits
fi

# Prints the rows of a query that stand for a problem and fails if there are any.
# The first argument names the judgement, the second the file with the rows.
judge() {
  node - "$@" <<'JS'
const { readFileSync } = require("node:fs");
const [judgement, file] = process.argv.slice(2);
const rows = JSON.parse(readFileSync(file, "utf8"));
const show = (title, found) => {
  if (found.length === 0) return;
  console.log(`${title}:`);
  for (const row of found) console.log(`  ${row.filter((value) => value !== "").join(" | ")}`);
};

// Mara pairs each unclear old link with every new link that it could be, and does not count them.
// Returns the rows of each contract and relation with fewer new links than old ones, because some
// old link is then lost whichever the others became.
function shortOfLinks(unclear) {
  // Columns: contract 0, relation 7, old declaration, path and line 8 to 10, new ones 11 to 13.
  const groups = Map.groupBy(unclear, (row) => JSON.stringify([row[0], row[7]]));
  const links = (group, from) =>
    new Set(group.map((row) => JSON.stringify(row.slice(from, from + 3)))).size;
  return [...groups.values()].filter((group) => links(group, 11) < links(group, 8)).flat();
}

if (judgement === "execution") {
  // Columns: path, line, suite, declaration, occurrences, contracts, case, state, missing.
  const bad = rows.filter((row) => row[0] === "" || row[7] !== "pass");
  show("error: tests in source that did not run and pass", bad);
  if (rows.length === 0) console.log("error: Mara found no test in source");
  console.log(`Tests in source: ${rows.length}, passed: ${rows.length - bad.length}`);
  process.exitCode = bad.length > 0 || rows.length === 0 ? 1 : 0;
} else if (judgement === "unmatched") {
  show("error: reported cases that fit no single test in source", rows);
  process.exitCode = rows.length > 0 ? 1 : 0;
} else {
  // `test-changes` starts with the outcome, `verification-changes` with the item and its ID.
  const column = judgement === "test-changes" ? 0 : 2;
  const having = (...outcomes) => rows.filter((row) => outcomes.includes(row[column]));
  // Editing an accepted decision gives `review`, and renaming a test gives `ambiguous`.
  const short = shortOfLinks(rows.filter((row) => row[column + 1] === "link-unclear"));
  show(
    `${judgement}, to review`,
    having("review", "ambiguous").filter((row) => !short.includes(row)),
  );
  show(`error: ${judgement}, fewer new links than old links that they could replace`, short);
  const known = ["complete", "review", "ambiguous"];
  const lost = rows.filter((row) => !known.includes(row[column]));
  show(`error: ${judgement}, checks lost or not comparable`, lost);
  const bad = [...short, ...lost];
  const complete = having("complete").length === 1;
  if (!complete) console.log(`error: ${judgement} did not complete the comparison`);
  process.exitCode = bad.length > 0 || !complete ? 1 : 0;
}
JS
}

check_results() {
  local report missing=
  for report in "$nextest_report" "$vitest_report"; do
    if [[ ! -s $report ]]; then
      echo "error: this run wrote no test report at $report" >&2
      missing=yes
    fi
  done
  [[ -z $missing ]] || return 1

  cargo metadata --format-version 1 --no-deps --locked >"$scratch/metadata.json" || return 1
  pnpm --silent mara results read "$nextest_report" --reporter nextest \
    --cargo-metadata "$scratch/metadata.json" --candidate "$candidate" \
    --output "$scratch/nextest.json" || return 1
  pnpm --silent mara results read "$vitest_report" --reporter vitest \
    --candidate "$candidate" --output "$scratch/vitest.json" || return 1
  node -e '
    const { readFileSync, writeFileSync } = require("node:fs");
    const [output, ...lists] = process.argv.slice(1);
    writeFileSync(output, JSON.stringify(lists.flatMap((list) => JSON.parse(readFileSync(list, "utf8")))));
  ' "$scratch/cases.json" "$scratch/nextest.json" "$scratch/vitest.json" || return 1

  local results=(--input "candidate=$candidate" --input "test_case=@$scratch/cases.json"
    --complete test_case)
  pnpm --silent mara query view test-execution "${results[@]}" \
    --output "$scratch/execution.json" || return 1
  pnpm --silent mara query execute unmatched-cases "${results[@]}" \
    --output "$scratch/unmatched.json" || return 1
  local status=0
  judge execution "$scratch/execution.json" || status=1
  judge unmatched "$scratch/unmatched.json" || status=1
  return "$status"
}

check_changes() {
  local base
  # Without a base nothing shows that the change kept its checks, so this is a failure.
  if ! base=$(git merge-base origin/main HEAD); then
    echo "error: no merge base with origin/main, so lost checks cannot be found." \
      "Fetch the whole history of origin/main and try again." >&2
    return 1
  fi
  # A commit on `main` went through this comparison in its pull request.
  if [[ $base == "$candidate" ]]; then
    echo "Lost checks: nothing to compare, because $base is already on origin/main"
    return 0
  fi
  echo "Lost checks: comparing $candidate with $base"

  git -c core.hooksPath=/dev/null worktree add --quiet --detach "$scratch/base" "$base" || return 1
  # The same Mara for both sides, whichever the base pinned.
  pnpm --silent mara --no-daemon --project "$scratch/base" query execute verification-snapshot \
    --input "snapshot_revision=$base" --output "$scratch/baseline.json" || return 1
  local view status=0
  for view in verification-changes test-changes; do
    pnpm --silent mara query view "$view" --input "baseline=@$scratch/baseline.json" \
      --complete baseline --input "baseline_revision=$base" \
      --input "snapshot_revision=$candidate" --output "$scratch/$view.json" || return 1
    judge "$view" "$scratch/$view.json" || status=1
  done
  if [[ $status -ne 0 ]]; then
    echo "If origin/main moved, run \`git fetch origin\` and try again." >&2
  fi
  return "$status"
}

status=0
check_results || status=1
check_changes || status=1
if [[ $status -ne 0 ]]; then
  echo "error: the verification check failed" >&2
fi
exit "$status"
