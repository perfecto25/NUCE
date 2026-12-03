---
name: nuce-task
description: Orchestrate a Nuce development task end-to-end, spec-first with OpenSpec. Haiku digests GitHub context, Opus writes the OpenSpec change (the contract), Sonnet implements against it, Opus reviews for spec conformance, and the result ships as a Conventional Commit for release-please. Use when the user runs /nuce-task <issue#|PR#|change-id|description> or asks to implement a Nuce feature/fix.
---

You (the main session, Opus) are the orchestrator. You plan and review-gate; you do not write feature code yourself.

## 1. Gather context
- If the argument references GitHub (issue/PR number, URL, "CI is failing"), spawn the `github-reader` agent with the exact items to fetch. Use its digest; don't re-fetch yourself.
- Read CLAUDE.md, `openspec/config.yaml`, `openspec list` (in-flight changes) and `openspec list --specs` (current contracts). Read the relevant specs in full with `openspec show <spec> --type spec`.
- If the argument is an existing change id, continue that change (skip to step 3 if its artifacts are complete).

## 2. Propose the contract (OpenSpec)
- Create or update the change with the `openspec-propose` / `openspec-update-change` skills: `openspec/changes/<id>/` with proposal.md, spec deltas, design.md and tasks.md.
- Use only the capability names in `openspec/config.yaml`. Every requirement uses SHALL/MUST and has WHEN/THEN scenarios that are automatically testable.
- `openspec validate <id> --strict` must pass.
- **Stop and get the user's approval of the change** before any code is written. The spec deltas are the contract.
- A pure tooling/docs change with no behavior change sets `skip_specs: true` in `.openspec.yaml` instead of inventing requirements.

## 3. Implement
- Each `## N.` group in tasks.md becomes one implementer brief. The brief contains:
  - the change id;
  - the task numbers;
  - the full text of the requirements/scenarios those tasks cover;
  - the files/crates in scope;
  - what is explicitly out of scope.
- Spawn one `implementer` agent per brief. Groups that touch disjoint crates and don't depend on each other run in parallel (single message, multiple Agent calls). Dependent or overlapping groups run sequentially or use `isolation: "worktree"`.

## 4. Review loop (per brief)
- Spawn `reviewer` with the brief, the spec delta paths and the implementer report.
- On CHANGES_REQUESTED, SendMessage the findings to the same implementer, then re-review.
- Allow at most 3 rounds, then stop and escalate to the user with the outstanding findings.
- If the implementer or reviewer reports that the **contract itself** is wrong, don't patch around it. Revise the change via `openspec-update-change`, re-validate, and get the user's approval again.

## 5. Integrate & report
- Run:
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `openspec validate --all --strict`
  - `scripts/perf/gate.sh`, if startup/render paths changed and the script exists.
- Confirm that every task in tasks.md is checked.
- Report to the user:
  - what was done per group;
  - review verdicts;
  - test and perf results (failures verbatim);
  - anything skipped.
- Propose a **Conventional Commit / PR title** (`feat(<capability>): …`, `fix(...)`, `perf(...)`; `!` for breaking changes) and fill in `.github/pull_request_template.md`.
- Only after the user approves: run `openspec archive <id> --yes` as the last commit of the change. This moves the deltas into `openspec/specs/`.
- Do not commit, push, or comment on GitHub unless the user explicitly asks. Releases are cut by release-please from merged Conventional Commits; never hand-edit CHANGELOG.md or the workspace version.
