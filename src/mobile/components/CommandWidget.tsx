import { For, Show } from "solid-js";
import { Button } from "../../components/ui";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { rpc } from "../../transport";
import type { AgentCommand } from "../config/agentCommands";
import { getAgentCommands } from "../config/agentCommands";
import { retryWrite } from "../utils/retryWrite";
import { sendSessionText } from "../utils/submitAgentReply";
import styles from "./CommandWidget.module.css";

interface CommandWidgetProps {
	sessionId: string;
	agentType: string | null | undefined;
	awaitingInput?: boolean;
	onDismiss: () => void;
}

export function CommandWidget(props: CommandWidgetProps) {
	const commandSet = () => getAgentCommands(props.agentType);

	let sending = false;

	async function send(text: string) {
		if (sending) return;
		sending = true;
		const sent = await sendSessionText({
			sessionId: props.sessionId,
			text,
			agentType: props.agentType,
			awaitingInput: () => props.awaitingInput,
		});
		sending = false;
		// Dismiss only once the text was sent; otherwise keep the sheet open so
		// the user can retry.
		if (sent) props.onDismiss();
	}

	async function sendModel(model: string) {
		const cmd = commandSet().modelCommand;
		if (!cmd) return;
		await send(`${cmd} ${model}`);
	}

	async function sendPermissionToggle() {
		const seq = commandSet().permissionToggleSeq;
		if (!seq) return;
		try {
			await retryWrite(() => rpc("write_pty", { sessionId: props.sessionId, data: seq }));
			props.onDismiss();
		} catch (err) {
			const msg = err instanceof Error ? err.message : String(err);
			appLogger.error("network", `Permission toggle failed after retries: ${msg}`);
			toastsStore.add("Send failed", `Permission toggle failed: ${msg}`, "error", true);
		}
	}

	const handleBackdropClick = (e: MouseEvent) => {
		if (e.target === e.currentTarget) {
			props.onDismiss();
		}
	};

	const hasCommands = () => commandSet().commands.length > 0;
	const hasModels = () => (commandSet().models?.length ?? 0) > 0;
	const hasPermissionToggle = () => !!commandSet().permissionToggleSeq;
	const hasAnything = () => hasCommands() || hasModels() || hasPermissionToggle();

	return (
		<Show when={hasAnything()}>
			<div class={styles.backdrop} onClick={handleBackdropClick}>
				<div class={styles.sheet}>
					<Show when={hasCommands()}>
						<div class={styles.sectionLabel}>Commands</div>
						<div class={styles.commandRow}>
							<For each={commandSet().commands}>
								{(cmd: AgentCommand) => (
									<Button class={styles.chip} onClick={() => send(cmd.command)}>
										{cmd.label}
									</Button>
								)}
							</For>
						</div>
					</Show>

					<Show when={hasModels()}>
						<div class={styles.sectionLabel}>Model</div>
						<div class={styles.commandRow}>
							<For each={commandSet().models}>
								{(model: string) => (
									<Button class={styles.modelChip} onClick={() => sendModel(model)}>
										{model}
									</Button>
								)}
							</For>
						</div>
					</Show>

					<Show when={hasPermissionToggle()}>
						<div class={styles.sectionLabel}>Controls</div>
						<div class={styles.commandRow}>
							<Button class={styles.permissionChip} onClick={sendPermissionToggle}>
								Permission Toggle
							</Button>
						</div>
					</Show>
				</div>
			</div>
		</Show>
	);
}
