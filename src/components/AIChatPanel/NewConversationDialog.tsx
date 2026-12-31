import { type Component, createSignal, For, onMount, Show } from "solid-js";
import { ACP_AGENTS, type AcpChatAgent, GROK_APPROVAL_NOTICE } from "../../agents";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import type { ChatOpenRequest } from "../../services/acpClient";
import { registerModal } from "../../stores/modalStack";
import { cx } from "../../utils";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { IconClose } from "../ui/PanelWindowControls";
import { Select } from "../ui/Select";
import s from "./AIChatPanel.module.css";
import type { AcpChat } from "./useAcpChat";

export const NewConversationDialog: Component<{ chat: AcpChat; onClose: () => void }> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	registerModal(props.onClose, () => modalRoot);
	const [options, setOptions] = createSignal<ChatOpenRequest>({});
	const [opening, setOpening] = createSignal(false);
	const [detected, setDetected] = createSignal<Record<string, { path: string | null }>>({});
	const [detectionError, setDetectionError] = createSignal(false);
	onMount(() => {
		void invoke<Record<string, { path: string | null }>>("detect_all_agent_binaries", {
			binaries: ACP_AGENTS.filter((agent) => agent.plainChat).map((agent) => agent.binary),
		})
			.then(setDetected)
			.catch(() => setDetectionError(true));
	});
	const fields = [
		{ key: "profile", label: "Ego profile" },
		{ key: "workspace", label: "Workspace" },
		{ key: "executable", label: "ACP executable" },
	] as const;
	return (
		<div class={d.overlay} onClick={props.onClose}>
			<div
				ref={modalRoot}
				class={d.popover}
				role="dialog"
				aria-modal="true"
				aria-labelledby="new-chat-title"
				onClick={(event) => event.stopPropagation()}
			>
				<div class={d.header}>
					<h4 id="new-chat-title">New conversation</h4>
					<Button shape="icon" variant="ghost" class={d.headerClose} aria-label="Close" onClick={props.onClose}>
						<IconClose />
					</Button>
				</div>
				<div class={cx(d.body, d.fields)}>
					<label class={s.sessionSettingLabel}>
						Agent
						<Select
							aria-label="ACP agent"
							value={options().agent ?? "ego"}
							disabled={opening()}
							onChange={(event) =>
								setOptions((current) => ({
									...current,
									agent: event.currentTarget.value as AcpChatAgent,
									profile: undefined,
									executable: undefined,
								}))
							}
						>
							<For each={ACP_AGENTS.filter((agent) => agent.plainChat)}>
								{(agent) => (
									<option value={agent.id}>
										{agent.name}
										{agent.id !== "ego" && !detected()[agent.binary]?.path ? " — not found on PATH" : ""}
									</option>
								)}
							</For>
						</Select>
					</label>
					<Show when={detectionError()}>
						<p role="status">Adapter discovery unavailable; supply an absolute executable path.</p>
					</Show>
					<Show when={options().agent === "grok"}>
						<p>{t("acp.grokApprovalNotice", GROK_APPROVAL_NOTICE)}</p>
					</Show>
					<Show when={options().agent && options().agent !== "ego"}>
						<p>
							Uses existing authorized accounts. Sign in outside TUIC if needed. Ego profiles and AI Chat master
							instructions do not apply to adapters.
						</p>
					</Show>
					<For each={fields}>
						{(field) => (
							<Show when={field.key !== "profile" || !options().agent || options().agent === "ego"}>
								<label class={s.sessionSettingLabel}>
									{field.label}
									<Input
										aria-label={field.label}
										value={options()[field.key] ?? ""}
										placeholder="Use default"
										disabled={opening()}
										onInput={(event) => {
											const value = event.currentTarget.value.trim();
											setOptions((current) => {
												const next = { ...current };
												if (value) next[field.key] = value;
												else delete next[field.key];
												return next;
											});
										}}
									/>
								</label>
							</Show>
						)}
					</For>
					<Show when={props.chat.error()}>
						<p class={d.error} role="alert">
							{props.chat.error()}
						</p>
					</Show>
				</div>
				<div class={d.actions}>
					<Button type="button" disabled={opening()} onClick={props.onClose}>
						Cancel
					</Button>
					<Button
						type="button"
						variant="primary"
						disabled={opening()}
						onClick={async () => {
							setOpening(true);
							try {
								await props.chat.startSession(options());
								if (!props.chat.error()) props.onClose();
							} finally {
								setOpening(false);
							}
						}}
					>
						Create
					</Button>
				</div>
			</div>
		</div>
	);
};
