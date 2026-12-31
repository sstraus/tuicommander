# Isolate a Named Application Instance at Process Bootstrap

## Status

Accepted by Boss on 2026-09-11 as the prerequisite for ego Story 094's
production `tuic-remote` host proof.

## Problem

`tuic-remote` currently resolves the platform configuration directory and the
OS-keyring vault from fixed application-wide names. Changing `HOME` is not an
isolation boundary for a release build: the keyring remains global, and the
first configuration load may copy legacy files, import legacy credentials,
persist them into the default vault, and delete their original entries before
the daemon binds its socket.

An external black-box harness therefore cannot launch a production daemon in a
disposable home directory without risking mutation of the operator's real
TUICommander state. The identity must cover every persistent namespace and must
be fixed before any persistence code runs.

## Decision

The process owns one immutable `AppInstance`, selected at bootstrap.

- Omitting `--instance` selects the default instance and preserves the existing
  platform config path, keyring service/user tuple, and every existing migration.
- `tuic-remote --instance <id>` selects a named instance before `--set-password`
  or server startup touches configuration, credentials, logging, or sockets.
- A named identifier is one lowercase ASCII DNS label: 1-63 characters,
  alphanumeric at both ends, with internal hyphens allowed. `default` is
  reserved. Empty values, uppercase aliases, separators, traversal syntax,
  controls, whitespace, and any other character are rejected.
- A named instance stores files below
  `<platform-app-config>/instances/<id>/` and stores its credential vault at
  keyring service `tuicommander-instance-<id>`, user `vault`.
- Named instances start from their own empty state when a file or vault entry is
  absent. They never scan, copy, hydrate from, persist into, or delete default or
  legacy config and keyring locations. This includes the dynamic legacy MCP
  credential lookup.
- The release keyring remains mandatory. A named daemon proves that its vault is
  readable before it binds; an unavailable vault is a startup error, never an
  empty-vault interpretation or file-backed fallback.
- Debug builds keep their existing file-backed credential adapter, but its file
  follows the same instance namespace so development and automated tests cannot
  cross named-instance state.
- Runtime instance switching is unsupported. Selecting a different instance
  after any code has observed the process instance is an error.

The ego harness pins and verifies the exact built artifact digest before launch.
That artifact identity is the capability proof for `--instance`; TUICommander
does not add a second runtime capability or version endpoint for this purpose.

## Why Existing Mechanisms Are Insufficient

`HOME`, `XDG_CONFIG_HOME`, and a temporary working directory can redirect files
but cannot namespace the native keyring. The existing fixed vault cache also
assumes one identity for the life of the process. Selecting only a config path
would leave credentials shared, while selecting only a vault would still permit
legacy config migration. A late selection inside `run_remote` is unsafe because
argument handling such as `--set-password` also reads configuration.

## Alternatives Considered

1. Run a debug daemon with its file-backed credential store. Rejected because
   the required proof concerns the packaged production artifact.
2. Add independent config-directory and vault overrides. Rejected because two
   knobs can disagree and create a mixed identity whose files and secrets belong
   to different instances.
3. Disable migration globally for remote mode. Rejected because it would change
   default-instance compatibility and still would not namespace new writes.
4. Add a capability-probe CLI command. Rejected because the consuming harness
   already pins the exact artifact digest; a second public contract would add no
   stronger evidence and an old binary could ignore an unknown probe argument.

## Trade-offs

The instance identifier becomes a stable external name and its validation is
intentionally strict. Renaming an instance is a manual move of both file and
keyring state, not an automatic migration. Each named instance has an independent
vault cache and configuration tree, so credentials and settings are not shared
unless the operator copies them explicitly.

In return, every persistent effect is derived from one value and the default
desktop and daemon behavior remains byte-for-byte compatible at its existing
locations.

## Failure Semantics

Invalid, duplicate, or late instance selection terminates before any persistent
read or write. A named daemon whose keyring cannot be opened terminates before
network bind. Missing named state means fresh named state; it never triggers a
fallback. Failed writes retain the existing transactional behavior within that
instance and cannot modify another instance's cache or storage.

## Lifecycle and Ownership

The binary parses and selects the instance. The application-instance module owns
validation, immutability, and namespace derivation. The configuration adapter
owns instance-scoped file paths and default-only file migration. The credential
adapter owns the instance-scoped vault tuple, default-only legacy migration, and
startup vault probe. `run_remote` owns the fail-before-bind ordering. Callers do
not construct paths or keyring names independently.

### Folder ownership before desktop boot

Desktop startup selects the immutable instance, resolves its platform folder
without migration, and takes the exclusive `instance.lock` before initializing
file logging or loading configuration. The lock stays held through shutdown
cleanup and is released as the last step of the `RunEvent::Exit` callback, before
Tauri starts an update replacement process. It is also the liveness signal used
by stale-instance retention. If a failed legacy migration selects its source
folder, startup must also own that folder before it continues.

A named remote daemon holds the same lock for stale-instance retention. A
default-instance daemon does not take this lock: retention only checks named
folders under `instances/`, and the default daemon can run beside the desktop.

Startup retries lock contention for up to five seconds to let releases 2.1.4-2.1.6 exit during an update handover; other lock errors fail immediately.

If another process owns the folder, startup prints an ownership diagnostic and
exits without loading configuration, generating credentials, installing hook
assets or running retention. Release builds first use a windowless,
notification-only single-instance plugin path to focus the installed app; this
path does not run product startup. Debug builds exit directly. The default
profile and every named profile use the same ownership decision. Distinct named
debug instances can still run at the same time.

This ordering does not change credential generation, token persistence or the
credential-store differences between debug and release builds.
