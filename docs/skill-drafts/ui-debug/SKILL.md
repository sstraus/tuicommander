---
name: ui-debug
description: Diagnose TUICommander crash screens, blank or frozen WebViews, and missing terminal rendering with TUIC debug invoke_js, app logs, and Web Inspector. Separate frontend, backend, and PTY failures before recovery.
---

# Debug a live TUICommander UI

Start with read-only evidence. Do not restart Tauri or Vite, reload the WebView, clear caches, or touch active PTYs just to diagnose. Confirm the target: TUIC `debug` reaches the connected instance, not an isolated build by default.

1. Call TUIC `debug` with `action=invoke_js`, then fetch `action=logs, source=eval_js`. An `ok` dispatch does not prove the JS ran. Look for the matching result and correlate app errors and diagnostics with the document start time.

   ```js
   const heading = [...document.querySelectorAll('h2')]
     .find(el => el.textContent === 'TUICommander crashed');
   return {
     probe: 'ui-crash-triage', url: location.href, ready: document.readyState,
     started: new Date(performance.timeOrigin).toISOString(),
     navigation: performance.getEntriesByType('navigation')[0]?.type,
     crash: heading ? [...heading.parentElement.querySelectorAll('pre')].map(el => el.textContent) : null,
     terminals: window.__TUIC__?.terminals().length,
   };
   ```

2. A crash screen with a matching JS result means the WebView still executes JS, not that the app rendered. Confirm surviving PTYs independently with backend activity or reconnect logs. If evaluation does not return, check heartbeat and WebView recovery logs before calling it a crash or a blocked thread. A stuck grid-frame warning alone does not establish either.

3. For `Importing a module script failed.`, capture the request URL and status from Web Inspector before reload. Error boundaries can suppress global logging, and Resource Timing can omit failed requests. For Vite `504 Outdated Optimize Dep`, fetch the importer from the running dev server and replay the exact versioned dependency URLs in its transformed response. Check the manifest and lockfile separately: a stale optimizer URL does not prove an upgrade. A backend skew banner does not prove causation either.

4. Report the failing layer, direct evidence, what survived, and what is unknown. A WebView reload and a Tauri restart have different effects on PTYs. If asked to fix, verify the failed request path and confirm a panel-load error no longer replaces the workspace. Do not run a second Vite against the live server's dependency cache.

See `docs/backend/diagnostics.md` and `docs/guides/agent-testing-rules.md` in the TUICommander checkout for recovery and isolated test rules.
