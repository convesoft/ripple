<a id="01MAN06ZAQTHE3C2WBN6C7FG35"></a>

## Compare Rust items by identity and content

| Type | Decision |
| --- | --- |
| ID | ADR-ITEM-HASHES |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Justifies | [REQ-ITEM-CHANGES](#01MAN06ZB972HFNQC4XVCT8KGG) |
| Justifies | [REQ-UNCERTAIN-CHANGES](#01MAN06ZC8GHAHRNZH1DWM83SG) |

Coverage tells us which functions a test ran. A hash tells us whether a function changed. Match each function or method by its identity in the Rust source, then compare its normalized content with the version the test ran.

For example, an ordinary comment above `search` moves its lines. Its hash stays the same. Replacing `<` with `<=` in the function changes the hash and selects tests that ran `search`.

Two versions of unchanged code differ if the code moved and can observe its position. `line!()`, `column!()`, `Location`, and a macro that Ripple does not know show this in the code itself. A call to a `#[track_caller]` function does not, because the attribute can stand in another file or package. So Ripple first gathers the names of all functions and methods with this attribute from the Rust files of the workspace, and then reads each file with these names.

- The attribute counts inside `cfg_attr`, at the start of the body, on the declaration of a trait method or an external function, and on an implementation. Names that `use a as b` gives also count, through several imports if needed.
- Ripple reads declarations and uses from the syntax tree, in every position, including patterns and signatures. It reads plain tokens only for the names that imports give, in the arguments of macros, and in code that the parser does not know. If the attribute stands in such code, it marks every function there, and each can be a method.
- Ripple compares names, not what they resolve to, so anything else of the same name only selects more tests. All names with a letter outside ASCII count as the same, because the compiler normalizes their spelling. A field or a module does not count, except in the arguments of a macro. A name after a dot counts only if a function of that name takes `self`.
- A parameter or local variable counts like the function of the same name. Whether it hides the function depends on scopes, imports, and `cfg`, and each attempt to decide this left out tests.
- A function that uses one of them counts as moved when any of its tokens moved. The call can stand apart from the name, as in `let f = here;`. A function pointer reports the definition, so a definition names itself.
- Outside functions, only expressions count, such as the value of a constant. An import or a declaration calls nothing.

In Mara at `1647e40a`, 909 of 3,996 functions gain a position through this, because helpers have names such as `check` and `rows` that variables share. It matters only when lines shift above such a function.

These calls stay unnoticed after a line shift:

- `#[track_caller]` functions of the standard library, such as `unwrap`, and of external crates. Counting `unwrap` would select almost every test after a line shift, usually for the line in a panic message.
- Calls that name no method: operators, `?`, `into()`, and `for`.
- A type that the body of a function chooses behind `impl Trait`, if a test observes it without running the function.
- Functions whose name or attribute comes from a macro, and those in generated code or in a file without the extension `rs`.

Git line ranges need the original revision. Hashing whole files would also rerun tests of unrelated functions. A hash alone cannot tell two methods with identical bodies apart.

---

<a id="01MAN06ZB0967B2FT1T9FVXBNC"></a>

## Use Git when the workspace has it

| Type | Decision |
| --- | --- |
| ID | ADR-OPTIONAL-GIT |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-WORKSPACE-CHANGES](#01MAN06ZBG5DTM75EK74RT8V5W) |
| Justifies | [REQ-PATH-BASE](baseline.mara.md#01MAN08925C9F1M6GNRDQHDHZS) |

A source archive and a checkout can contain the same Rust program. Both can supply the source and coverage Ripple needs.

Use Git to narrow the list of files to compare and to report revision history in CI. A commit alone cannot identify uncommitted changes. Requiring access to the collection commit would also rule out a copied baseline in a shallow checkout.

---

<a id="01MAN06ZB972HFNQC4XVCT8KGG"></a>

## Select tests that executed a changed item

| Type | Requirement |
| --- | --- |
| ID | REQ-ITEM-CHANGES |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

Compare each item's normalized hash with the hash recorded for the test that ran it. A change to a function's signature, attributes, or body selects its covering tests. Ignore ordinary comments, formatting, and line shifts when they leave the item's meaning unchanged.

---

<a id="01MAN06ZBG5DTM75EK74RT8V5W"></a>

## Find changes with or without Git

| Type | Requirement |
| --- | --- |
| ID | REQ-WORKSPACE-CHANGES |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-REPEATED-CHANGES](background.mara.md#01MAP10F11CWP1BBWFG9S1DM5B) |

Compare the current workspace with the inputs at the last successful refresh. Include additions, edits, deletions, and both paths of a rename. In Git this includes intervening commits, staged and unstaged changes, and untracked inputs. Without Git, use the saved input paths and content.

The baseline in use is no input, wherever it lies and even if Git tracks it. The same holds for its lock file, its temporary file, and the files that SQLite names after it. If a stored baseline lists such a path as an input, the comparison ignores it.

What lies in the target directory of the request is no input either, whether or not the directory has a cache mark or an ignore rule. This covers the directory that Cargo reports and the one that `--target-dir` names. A file there still counts if Git tracks it or the stored baseline lists it. Ripple recognizes the directory by its exact path and follows no link below the workspace root to find it. If a package of the workspace lies in it, even one whose manifest is a link, only a cache mark or an ignore rule leaves its files out.

A change handled by a successful refresh cannot widen later selections unless that input changes again. Retained coverage from an older revision does not move the comparison point back.

---

<a id="01MAN06ZBRWNE7Q7225458V7JV"></a>

## Respect the requested nextest suite

| Type | Requirement |
| --- | --- |
| ID | REQ-TEST-SCOPE |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-LOST-CHILD](collection.mara.md#01MAN07Q6TW2RXSXNXZ7911TGZ) |
| Mitigates | [RISK-PROFILE-OVERRIDE](background.mara.md#01MAP10F2WXG4H8WCEKT6PSHJD) |
| Mitigates | [RISK-STALE-INVENTORY](background.mara.md#01MAP1A75X95VC9BVN3ZTNFYKK) |

The eligible tests are those nextest would run for the requested packages, targets, profile, filters, and ignored-test settings. Within that set, include matches from coverage or path rules, new tests, and tests with missing or known incomplete coverage. Identify a test by package, nextest binary ID, and test name.

A profile or explicit filterset can exclude a binary from collection. Preserve that exclusion when refreshing the baseline. A later run that includes those tests must treat missing coverage conservatively.

Build Ripple's execution filter from current eligible identities. Omit stale baseline IDs for deleted or renamed binaries. Keep other selected tests in the same crate and group. Treat cases in a renamed binary as new tests. Only return an empty selection when successful discovery confirms that no eligible cases match.

---

<a id="01MAN06ZC0V1V70D1DP820SEM9"></a>

## Select tests by changed path

| Type | Requirement |
| --- | --- |
| ID | REQ-INPUT-RULES |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-LOST-CHILD](collection.mara.md#01MAN07Q6TW2RXSXNXZ7911TGZ) |
| Mitigates | [RISK-INDIRECT-INPUTS](#01MAN06ZD2595PAT8RAX52RD7Y) |

A workspace rule pairs path globs with a nextest filterset. A matching change adds all eligible tests that satisfy the filterset, even when they have no coverage of that path. Rules can select a whole test binary or individual tests by name.

A rule only adds tests if the build depends on the matching file. This holds if a crate compiles it in, for example with `include_str!`, or if a build script reads it. The change then selects what it would select without the rule, and the tests of the rule as well. Only the filterset `none()` can silence such a file, and only if every matching rule has it. Name each silenced file and its rules in the result, so that a broad pattern cannot drop tests unnoticed.

For a path that is no Rust file and on which the build does not depend, a matching rule decides alone. This covers a file outside every package and a fixture that a test reads when it runs. Without this, a rule for `packages/**` could never replace the full suite with a few tests.

Match each pattern against the whole path from the reported root. `*` matches any run of characters, `/` included, so `*.snap` covers every directory. `**` as a whole component matches any number of components. Every other character is literal. Reject `?`, brackets, braces, and backslashes. A rename matches through its old or new path. If several rules match, combine their tests.

Reject a rule that Ripple cannot apply, and name the field and the correction. Pass the filterset to nextest once a changed path matches the rule. A filterset that nextest rejects is an error, since treating it as empty would lose tests.

Mara uses one rule for the host tests when a Node or browser input changes. Another selects named tests that interrupt the CLI when its Rust sources change.

---

<a id="01MAN06ZC8GHAHRNZH1DWM83SG"></a>

## Widen the selection when a change cannot be attributed

| Type | Requirement |
| --- | --- |
| ID | REQ-UNCERTAIN-CHANGES |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-INDIRECT-INPUTS](#01MAN06ZD2595PAT8RAX52RD7Y) |

If an item disappears or its identity is ambiguous, include all tests linked to any possible match. Widen to the affected suites when a change can alter code outside those mappings. Examples include module declarations, macros, and a line shift that changes the value of `line!()`. If Ripple cannot bound the impact, request the full eligible suite.

---

<a id="01MAN06ZCKEKQ5B22QH9RX7SWJ"></a>

## Run the selection or explain the full run

| Type | Requirement |
| --- | --- |
| ID | REQ-RUN-PLAN |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

For the same inputs, `run` executes the tests that `select` names. A valid empty selection runs no tests. If the baseline is absent or incompatible, or Ripple cannot establish a safe selection, `select` reports why and `run` executes the full eligible suite. Both commands explain the reason for each selection or fallback.

---

<a id="01MAN06ZD2595PAT8RAX52RD7Y"></a>

## A test can depend on code it never executes directly

| Type | Risk |
| --- | --- |
| ID | RISK-INDIRECT-INPUTS |
| Status | Accepted |
| Kind | Operational |
| Threatens | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

A build script can read a fixture, a constant can be inlined, and a browser can load WebAssembly built from Rust sources. Runtime coverage alone cannot show every dependency. Keep explicit input rules and full suites for changes that coverage cannot explain.

---

<a id="01MAPPBZ8F4CDDH67B12DZZ5MC"></a>

## Give each changed path one effect, then judge each eligible test

| Type | Decision |
| --- | --- |
| ID | ADR-CHANGE-EFFECTS |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Justifies | [REQ-ITEM-CHANGES](#01MAN06ZB972HFNQC4XVCT8KGG) |
| Justifies | [REQ-UNCERTAIN-CHANGES](#01MAN06ZC8GHAHRNZH1DWM83SG) |
| Justifies | [REQ-TEST-SCOPE](#01MAN06ZBRWNE7Q7225458V7JV) |
| Justifies | [REQ-RUN-PLAN](#01MAN06ZCKEKQ5B22QH9RX7SWJ) |

A selection takes two steps, and one function owns both. `select` prints its answer, `run` executes it, and `collect --diff` collects it.

The first step needs no build. Compare the current inputs with those of the refresh point and give each changed path the widest effect that applies. An edit to only comments or formatting of a Rust file is `harmless`, even if tests have hits in the file that name no function, because nothing compiled differs. The exception is a file that a build script can read as text.

| Effect | When | Tests |
| --- | --- | --- |
| `harmless` | Only comments or formatting of a Rust file differ. Or the context read the file, as it reads a manifest or the lockfile, and its input matches. | None |
| `tests` | A function differs, a file with hits outside every function differs, or unchanged code moved and can observe its position. | Those that recorded the function or the file |
| `packages` | The change can alter code that no hit names, or no evidence explains the path. The path lies in a local package, or it is a compiled file with hits and without the extension `rs`. | Every eligible test of those packages and of the local packages that depend on them |
| `unbounded` | The same, and the path lies in no local package. | The full eligible suite |

A test recorded a function with the hash of each definition that shared its name. The function differs for that test when the current definitions are another set. This covers an edit, a removal, and an ambiguous name alike.

A function that is added, a change outside every function, a file that does not parse, and a function that can run or generate code during compilation all have the effect `packages`. An unchanged function that moved and can observe it has this effect too if either version can run during compilation, as a `const fn` can. The same holds if its signature names a `#[track_caller]` function of the workspace, as in `fn row() -> [u8; here()]`, or if it names one and its body declares an `impl`, a macro, an `extern` block, or an item with a symbol name of its own, such as a `#[no_mangle]` static. A declaration in the arguments of a macro counts too, because the macro can pass it on. A test can observe such a position without running the function. Any other function with an attribute macro or such a declaration stays with the tests that recorded it, or every line added above a function with an attribute would select its whole package. So does a path that is no Rust file, has no hits, and matches no rule, since a build script or a test can read it. A rule explains such a path, whatever its filterset is, so only the tests of the rule are selected. This does not hold for a path on which the build depends.

The build depends on a path if a crate compiles the file in, if a build script reads it, or if it lies in a package with a `proc-macro` target. Ripple first finds what the path selects without any rule. A rule that names tests takes nothing from that, not even the full suite, and adds its tests. Rules with the filterset `none()` declare that the path affects no test, so they remove what follows from the build. If several rules match the path, each must have this filterset. Only the text `none()` counts, whatever spaces it holds. A filterset that happens to match no test still names tests.

No rule silences code. This covers a changed function, a file with hits, the source of a build script, and a Rust module that such a script compiles. If a script names a Rust file or reads it as text, `none()` removes only what the script adds. `select` lists a path as silenced exactly if the rules removed a package or the full suite from its effect. It judges this by package, because that needs no build.

A package depends on another through its normal, development, and build dependencies, directly or not. A local package that enters through `paths`, `[patch]`, or `[replace]` counts as a dependency of every local package, since it can stand for any other package.

The compiler also reads files without the extension `rs`, through `include!`, `include_str!`, or `include_bytes!`. Ripple does not parse them, because an included file can be a fragment. The compiler lists source and data alike, so Ripple treats both as code outside every function. The baseline records which packages compiled each such file in the last refresh. Records that the build directory keeps from other builds do not count, unless an artifact of this build has no record of its own. An edit has the effect `packages` for the package of the path and for every package that compiled the file. The tests with hits in the file are selected too. The rules for other paths still hold with these differences:

- If a test has hits in the file, the file holds code, and no rule can silence it. The effect is `packages` even if the path lies in no local package.
- If no test has hits in the file, it can be data that a program also reads when it runs. Without a rule, the effect is `unbounded` if the path lies in no local package, even if the context read the file.
- A rule that names tests changes nothing about this and adds its tests.
- A rule with the filterset `none()` silences a file without hits, so its edit selects no test, even in a package with a `proc-macro` target. `select` lists the file with its rules.
- If the context read the file, such as a manifest that a test includes as text, a matching input does not make the change `harmless`, because the text differs. Only `none()` can silence it.
- If the compiler reached a file through a symbolic link whose name lacks the extension `rs`, the baseline records the same packages for the link and for the file. This holds for a link to a directory and for each link in a chain. If only data lies behind the link, rules treat the link like the file.

A package can also compile a Rust file that lies in another package, through `#[path]` or `include!`. The baseline then records every package that compiled the file. If only the package nearest above a Rust file compiles it, the baseline records nothing, since the place of the file shows it. A change with the effect `packages` reaches the recorded packages and their dependents besides the package of the path. An edit to a function that hits can name stays with the tests that recorded it. No rule silences such a file. If it lies in no local package, a change that no hit can name stays `unbounded`. The compiler lists a Rust file that `include_str!` reads as text in the same way, so its package counts too. An edit to a function or a comment of that file still misses the tests that read the text, which `rpl-xa88h9` tracks.

If a symbolic link on the way to a Rust file then leads elsewhere, that counts as a change outside every function for each package that compiled the file through the link, and it also selects the tests that ran a program of these packages or of their dependents. The baseline stores the target of each link, so an edit to the file behind an unchanged link `a.rs` still selects by function.

No rule silences such a link when it leads elsewhere, whatever its name is. This includes a link to a directory and one in the middle of a path. The baseline stores for each link whether Rust lies behind it. That holds if a file behind it has the extension `rs`, or if a test has hits in one. A file without either counts as data, even if it holds constants. A link with the extension `rs` always counts.

Cargo compares only the times of the files that links lead to, so it reuses the old binary if the new file is older than the last build. A collection builds again in that case, as [ADR-COLLECTION-INPUTS](collection.mara.md#01MAPJPR6FAN3BGACPRKVES06T) describes, but `run` selects the tests and then behaves like plain `cargo nextest run`, which can start the old binary.

A build script and a procedural macro run during compilation and leave no hit. So any change that is not `harmless` has the effect `packages` if it is in the source file of a build script or in a Rust file that lies in a package with a `proc-macro` target. It is `unbounded` outside every local package. If the build script belongs to another package than the path, that package and its dependents count too.

Both can also call functions of a local library. A Rust file counts as such code if a build dependency of a local package, or a package with a `proc-macro` target, reaches the package of the file, or another package that compiles the file, through normal dependencies. This includes a package with a `proc-macro` target that compiles the file itself. Any change to the file that is not `harmless` has the effect `packages`, with the cause `compile-time`, for the package with the build dependency or the procedural macro, and for its dependents. Every other test that uses the file still needs a hit in what changed, unless the change has another cause. So an edit to a function reaches only these packages even if the file lies in no local package. Four points follow:

- `cargo metadata` names the kind of each dependency. Ripple counts optional dependencies and those of other targets without asking whether the build uses them. Development dependencies do not count, because only tests use them. A build dependency counts only if its package has a build script, because nothing else can call it.
- A package that enters through `paths`, `[patch]`, or `[replace]` always counts, since a remote build script or procedural macro can call it. An edit to a function in it, or in a library that it uses, selects every local package.
- Ripple judges by package. A file that only the tests of such a library compile counts too.
- No rule silences these files, not even one with the filterset `none()`.

A build script also reads files, and generated code can follow from them. Cargo keeps what a script printed, and rustc lists the files that it read for the script. rustc does not tell a module from the text of `include_str!`. A collection reads both after its build and stores the paths for each package. As for the files above, records of other builds do not count, since an earlier build can have used other features. A change to such a path has the effect `packages` for the package of the script and its dependents, with the cause `compile-time`. This adds to whatever the path selects by itself. Tests that ran code in the file need no more than that. The effect is `unbounded` if Ripple does not know the package.

| Input of the script | What counts |
| --- | --- |
| A path that the script names with `rerun-if-changed` | Any change, even to a comment. It also counts if the path appears, disappears, or becomes a file, a directory, or a link. A directory covers every file below it, and Ripple follows links to directories as Cargo does. This includes files of Git, such as `.git/HEAD`. |
| The source file of the script itself | Any change that is not `harmless`. Most scripts name this file only to limit when Cargo runs them again, so naming it does not make its comments count. Naming a directory that holds it does. |
| Any other file that rustc read for the script | Any change, even to a comment. |
| A symbolic link on the way to one of these paths | Any change of its target. |
| The package, if the script names no path | A change to a file that is no Rust file. Cargo also runs the script again after an edit to Rust code, but that would select the whole package each time. |

A rule that names tests adds them to all this. Only rules with the filterset `none()` stop a path from counting as an input of the script, and `select` then lists it as silenced. A changed function or other code in a Rust file that rustc read for the script still counts, as it does for every other Rust file. If a script names no path, `none()` for a file such as the README keeps an edit to it from selecting the package.

A build script that embeds the Git revision often names files under `.git`, so every commit selects the tests of its package and of the dependents. If those tests do not depend on the revision, add a rule for `.git/**` with the filterset `none()`. A rule that names the tests that check the revision would only add them.

[ADR-COLLECTION-INPUTS](collection.mara.md#01MAPJPR6FAN3BGACPRKVES06T) describes the files that no listing holds. These limits remain:

- A file that a script opens while it runs and does not name. If the script names no path, only a Rust file of its package and a file outside it are missed. A rule must name such files.
- A comment in the source file of a script that reads its own source.
- A link or file outside the reported root.
- A variable that a script reads and does not name with `rerun-if-env-changed`. `environment` must name it. A change to one that it names makes the baseline incompatible, as [ADR-CONTEXT-INPUTS](baseline.mara.md#01MAP9TW7KW2SQDD2QYVPJX44R) describes.

The context leaves out the `metadata` tables of a manifest, so a change to them is `harmless`. A build script that reads the `metadata` tables of a manifest must name the manifest, or a rule must. A script that names no path covers the manifest of its own package. A rule adds its tests whatever the effect of the path is. A declared `runtime` file does not count as read by the context, because its digest leaves out the executable bit. If only that bit changes, no evidence explains the path.

The second step needs the eligible tests, so Ripple builds and lists them. If a path is `unbounded`, it does so only when a rule matches a changed path. Nextest then checks the filterset of each such rule, and a wrong one is an error although the full suite would run. Each eligible test gets every reason that applies. A test without a reason is left out.

| Reason | Meaning |
| --- | --- |
| `changed-item` | The test recorded a function that differs. |
| `changed-file` | The test has hits in a changed file that name no function, and the change is not `harmless`. |
| `uncertain-change` | The test belongs to a package that a change can reach. `cause` says why. |
| `path-rule` | A rule matches a changed path, and its filterset matches the test. |
| `new-test` | The baseline has no evidence for the test. |
| `coverage-gap` | The test's coverage is incomplete or missing. |

Only eligible tests are judged, so the plan holds no test that the build lacks or the request excludes. A stored test that is absent or excluded now gets no verdict and stays in the baseline. This holds for `select` and `run`. `collect --diff` also judges excluded stored tests, and removes an absent one if the baseline is compatible.

The package of a path is the local package whose directory is nearest above it.

- A selector that collects tests path by path spreads the reasons of one test over several passes. Nothing then shows that every eligible test was considered.
- Running or wrapping a build script to see what it reads would change the build that is measured. Cargo already keeps what the script names.
- Parsing an included file as Rust would be a guess, since it can hold an expression or a part of an item.
- Letting any rule replace the packages that compile a file, or those with a script that reads it, loses the tests that depend on it. In Mara, a rule that added 24 host tests left out up to 17 tests that failed.
- Letting a rule that names tests replace the full suite with the packages that the build shows would need a second meaning of such a rule, and a test that reads the file when it runs could go missing.
- Evaluating a filterset to find out whether it selects nothing needs a build. A mistyped name would then silence a file.
- Treating an unexplained path as harmless loses the tests of a fixture that only a build script reads.
- Widening a library that a build script calls to all its dependents would select far more. The tests that use it as a normal dependency recorded its functions.
- Widening to the package of the path alone, as nx-rust does today, misses a dependent crate that inlines the changed code.
