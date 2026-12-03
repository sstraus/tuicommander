---
emits-to: [docs/codemap/repo-refresh, docs/codemap/web-transport]
---
# Repository watch (`repo-watch`)

Classifies filesystem changes and publishes repository invalidations, distinguishing Git state from working-tree edits.

- `src-tauri/src/repo_watcher.rs` — separate `GitState` and `WorkingTree` branches invalidate backend caches and publish `RepoChanged`. A Git-state emission cancels a redundant pending working-tree emission.

Search: repo watcher filesystem repo-changed notifications, GitState, WorkingTree, FSEvents, watcher debounce.

- `emits-to` [repo-refresh](repo-refresh.md): the desktop `repo-changed` payload is consumed by `useAppInit`.
- `emits-to` [web-transport](web-transport.md): the event bus carries `AppEvent::RepoChanged` to the SSE serializer in `sse_routes.rs`.

Behavior reference: inline tests in `repo_watcher.rs` assert event kind after watcher activity.
