# Custom mods

Use **Settings → Manage plugins → Custom → Open folder** to find this desktop's `custom/` directory. On default macOS installations it is `~/Library/Application Support/com.tuic.commander/custom/`.

Add a top-level `.js` or `.css` file. No manifest or restart is needed. The notification's **Review** shows new source or the diff against the previous approval. **Approve…** opens the native confirmation; **Reject** leaves the running version alone. New bytes cannot run until approved, and a restart loads only files whose current bytes match their approval. Deleting a file unloads it and clears its approval. Use the Settings switch to disable a mod across restarts without deleting it.

```js
export default (host, signal) => {
  host.log("info", "Custom mod loaded");
  return () => { /* remove effects not registered through the host */ };
};
```

JavaScript gets the full [PluginHost API](plugins.md) without capability checks. A mod is trusted code, not sandboxed. Registrations are disposed and the optional cleanup runs before replacement. CSS is applied as one stylesheet per mod. Relative imports, nested files, dotfiles and other extensions are not supported.

For agents, MCP `custom` has `guide`, `list`, `logs` and `reload`. Use IDs such as `custom:example.js`. Reload only retries approved content; there is no MCP or HTTP approval operation.
