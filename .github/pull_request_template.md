<!-- PR title must be a Conventional Commit, e.g. `feat(rendering): add glyph atlas`. It becomes the squash commit and drives release-please. Use `feat!:` / `BREAKING CHANGE:` for breaking changes. -->

## OpenSpec change
- Change id: `openspec/changes/<change-id>/`
- Spec deltas: <!-- capabilities + requirements added/modified/removed -->
- Tasks completed: <!-- e.g. 2.1–2.4 -->

## Tests per scenario
| Requirement / Scenario | Test (`// spec:` ref) |
|---|---|
| | |

## Performance impact
<!-- perf-gate numbers: first_frame median, idle RSS, idle CPU. "n/a" if no Rust changes. -->

## Review
- [ ] Reviewer agent verdict: APPROVE
- [ ] `openspec validate --all --strict` passes
- [ ] Archive commit included (`openspec archive <change-id>`) if this completes the change
