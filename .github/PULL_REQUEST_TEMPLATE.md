## What and why

<!-- What does this change, and what problem does it solve? Link the issue if there is one. -->

## How it was tested

<!-- The commands you ran, for example `cd cli && cargo test --locked`. -->

## Checklist

- [ ] `cargo test --locked` passes in each project touched (and in `cli` if `sim-engine` changed)
- [ ] New behavior has a test; a bug fix has a test that failed before it
- [ ] Changed snapshots (`cli/tests/snapshots/`, `cli/tests/annotate/`) were reviewed and are listed below
- [ ] No new clippy warnings
- [ ] `CHANGELOG.md` updated under `[Unreleased]` for user-facing changes
- [ ] README or `cli/docs/` updated if commands, flags or limits changed

See [CONTRIBUTING.md](CONTRIBUTING.md) for details.
