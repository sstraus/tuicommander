# Repository refresh (`repo-refresh`)

Owns frontend routing of repository invalidations and the revision state that panels read.

- `src/hooks/useAppInit.ts` — the `repo-changed` listener tells the per-frame coalescer whether a notification was `git-state`.
- `src/stores/repositories.ts` — `getGitRevision` reads the Git-only revision counter; `bumpGitRevision` increments both counters, while a working-tree change updates only the general revision.

Search: repo-changed frontend listener git-state revision bump, Git revision counter panels committed history, coalescer.

Behavior reference: `src/__tests__/hooks/useAppInit.test.ts` captures the listener, simulates `repo-changed`, and checks that the refresh is scoped to the changed repository.
