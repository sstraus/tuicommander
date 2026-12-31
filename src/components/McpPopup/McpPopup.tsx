import { type Component, createEffect, For, onCleanup, Show } from "solid-js";
import type { UpstreamStatusEntry } from "../../stores/mcpPopup";
import { mcpPopupStore } from "../../stores/mcpPopup";
import { registerModal } from "../../stores/modalStack";
import { onClickKeyDown } from "../../utils/a11y";
import { SETTINGS_SECTION_UPSTREAM_MCP } from "../SettingsPanel/sections";
import { Button } from "../ui/Button";
import s from "./McpPopup.module.css";

const STATUS_COLORS: Record<string, string> = {
	ready: "#98c379",
	connecting: "#e5c07b",
	circuit_open: "#e06c75",
	disabled: "#5c6370",
	failed: "#e06c75",
	authenticating: "#61afef",
	needs_auth: "#e5c07b",
};

export const McpPopup: Component<{ onOpenSettings: (tab: string, section?: string) => void }> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	let overlayRef: HTMLDivElement | undefined;

	// Event-driven status refresh + fallback poll while open
	createEffect(() => {
		if (!mcpPopupStore.state.isOpen) return;

		// Listen for upstream-status-changed events
		let unlistenFn: (() => void) | undefined;
		let disposed = false;
		mcpPopupStore.listenForStatusChanges().then((fn) => {
			// Registration is async: a popup closed meanwhile releases it at once.
			if (disposed) fn();
			else unlistenFn = fn;
		});

		// Slow fallback poll (10s) for robustness
		const timer = setInterval(() => mcpPopupStore.refreshStatus(), 10_000);

		onCleanup(() => {
			disposed = true;
			clearInterval(timer);
			unlistenFn?.();
		});
	});

	// Escape-to-close is handled centrally (stores/modalStack): registering routes
	// Escape to the popup close AND stops it reaching the terminal underneath.
	createEffect(() => {
		if (!mcpPopupStore.state.isOpen) return;
		registerModal(
			() => mcpPopupStore.close(),
			() => modalRoot,
		);
	});

	/** Get live status entry for a server by name */
	const getStatus = (name: string): UpstreamStatusEntry | undefined =>
		mcpPopupStore.state.status.find((u) => u.name === name);

	/** Whether a server is enabled (from config, not status) */
	const isEnabled = (name: string): boolean => {
		const server = mcpPopupStore.state.servers.find((s) => s.name === name);
		return server?.enabled ?? true;
	};

	/** Whether a per-project allowlist is active */
	const hasProjectScope = () => mcpPopupStore.state.projectAllowlist !== null;

	/** Whether a server is globally enabled but filtered out by project allowlist */
	const isProjectFiltered = (name: string): boolean => {
		if (!hasProjectScope()) return false;
		return isEnabled(name) && !mcpPopupStore.effectiveEnabledForRepo(name);
	};

	const handleOverlayClick = (e: MouseEvent) => {
		if (e.target === overlayRef) mcpPopupStore.close();
	};

	const openServicesTab = () => {
		mcpPopupStore.close();
		// The upstream MCP block is far below the fold of the MCP tab.
		props.onOpenSettings("mcp", SETTINGS_SECTION_UPSTREAM_MCP);
	};

	// Merge config servers with status for display — config is source of truth for the list
	const displayServers = () => {
		const servers = mcpPopupStore.state.servers;
		if (servers.length > 0) return servers;
		// Fallback: if config hasn't loaded yet, show status-only entries
		return mcpPopupStore.state.status.map((st) => ({
			name: st.name,
			enabled: st.status !== "disabled",
			transport: st.transport,
		}));
	};

	return (
		<Show when={mcpPopupStore.state.isOpen}>
			<div class={s.overlay} ref={overlayRef} onClick={handleOverlayClick}>
				<div ref={modalRoot} class={s.popup}>
					<div class={s.header}>
						<span class={s.title}>MCP Servers</span>
					</div>

					<div class={s.list}>
						<Show when={displayServers().length === 0}>
							<div class={s.empty}>No upstream MCP servers configured</div>
						</Show>
						<For each={displayServers()}>
							{(server) => {
								const st = () => getStatus(server.name);
								const enabled = () => isEnabled(server.name);
								return (
									<div
										class={s.item}
										role="button"
										tabIndex={0}
										onClick={() => mcpPopupStore.toggleServer(server.name)}
										onKeyDown={onClickKeyDown(() => mcpPopupStore.toggleServer(server.name))}
									>
										<span
											class={s.statusDot}
											style={{
												background:
													enabled() && !isProjectFiltered(server.name)
														? (STATUS_COLORS[st()?.status ?? "disabled"] ?? "#5c6370")
														: "#5c6370",
											}}
											title={
												isProjectFiltered(server.name)
													? "disabled for this project"
													: enabled()
														? (st()?.status?.replace("_", " ") ?? "unknown")
														: "disabled"
											}
										/>
										<div class={s.info}>
											<span class={s.name} style={{ opacity: enabled() ? 1 : 0.5 }}>
												{server.name}
											</span>
											<span class={`${s.badge} ${server.transport.type === "http" ? s.badgeHttp : s.badgeStdio}`}>
												{server.transport.type.toUpperCase()}
											</span>
										</div>
										<Show when={isProjectFiltered(server.name)}>
											<span class={s.filteredBadge} data-testid="project-filtered" title="Disabled for this project">
												project: off
											</span>
										</Show>
										<span class={s.tools}>{enabled() ? `${st()?.tool_count ?? 0} tools` : "off"}</span>
										<Show when={hasProjectScope()}>
											<input
												type="checkbox"
												class={s.projectCheckbox}
												data-testid="project-toggle"
												checked={mcpPopupStore.effectiveEnabledForRepo(server.name)}
												title={`Toggle for this project`}
												onChange={() => mcpPopupStore.toggleServerForProject(server.name)}
												onClick={(e) => e.stopPropagation()}
											/>
										</Show>
										<input
											type="checkbox"
											class={s.checkbox}
											checked={enabled()}
											onChange={() => mcpPopupStore.toggleServer(server.name)}
											onClick={(e) => e.stopPropagation()}
										/>
									</div>
								);
							}}
						</For>
					</div>

					<div class={s.footer}>
						<Button variant="ghost" onClick={openServicesTab}>
							Manage in Settings
						</Button>
					</div>
				</div>
			</div>
		</Show>
	);
};
