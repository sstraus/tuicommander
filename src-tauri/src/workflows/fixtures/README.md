# Workflow provider fixtures

`github-issue-opened.json` is the documented issue-opened event used by the trigger tests.
`github-issue-rest.json` and `github-pr-rest.json` are documented REST response examples
used by the GitHub polling tests. They are not live-provider evidence.

Released activity contracts are guarded by `run/native_host/catalog_fixture.rs` and
its `id@version` digest table. A changed released contract needs a new version; do
not regenerate the baseline. The table records known pre-existing drift for story
3715 separately from the original released digest.
