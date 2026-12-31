import { type Component, createEffect, createSignal, For, on, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import p from "../shared/panel.module.css";
import { Button } from "../ui/Button";
import { IconClose } from "../ui/PanelWindowControls";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import { browserDesign, browserDesignAgents, type DesignAgent, type DesignView } from "./browserClient";
import s from "./DesignPanel.module.css";

/**
 * Cards picked on the embedded page (Design Mode). The backend owns the cards
 * and the send path (idle gate, repository scope); this panel renders them.
 */
export const DesignPanel: Component<{
	tabId: string;
	view: DesignView;
	error?: string;
	onView: (view: DesignView) => void;
	onClose: () => void;
}> = (props) => {
	const [agents, setAgents] = createSignal<DesignAgent[]>([]);
	const [agent, setAgent] = createSignal("");
	const [sendError, setSendError] = createSignal("");

	const run = (command: Parameters<typeof browserDesign>[1]) =>
		browserDesign(props.tabId, command).then(props.onView, (err) => {
			setSendError(String(err));
			appLogger.warn("app", "browser: design command failed", err);
		});

	// The recipients are the live agents of the tab's repository; refresh when cards appear.
	createEffect(
		on(
			() => props.view.cards.length,
			(count) => {
				if (count === 0) return;
				browserDesignAgents(props.tabId).then(
					({ agents: rows }) => {
						setAgents(rows);
						if (!rows.some((row) => row.sessionId === agent())) setAgent(rows[0]?.sessionId ?? "");
					},
					(err) => appLogger.warn("app", "browser: design agents failed", err),
				);
			},
		),
	);

	const send = () => {
		setSendError("");
		void run({ op: "send", sessionId: agent() });
	};

	return (
		<aside class={s.panel} aria-label={t("browserTab.design.title", "Design feedback")} data-testid="design-panel">
			<div class={p.header}>
				<div class={p.headerLeft}>
					<span class={p.title}>{t("browserTab.design.title", "Design feedback")}</span>
					<Show when={props.view.cards.length > 0}>
						<span class={p.fileCountBadge}>{props.view.cards.length}</span>
					</Show>
				</div>
				<Button
					shape="icon"
					variant="ghost"
					title={t("browserTab.design.close", "Close")}
					aria-label={t("browserTab.design.close", "Close")}
					onClick={props.onClose}
				>
					<IconClose />
				</Button>
			</div>
			<div class={s.content}>
				<Show when={props.view.armed}>
					<p class={s.hint} role="status">
						{t("browserTab.design.picking", "Click an element on the page…")}
					</p>
				</Show>
				<Show when={!props.view.armed && props.view.cards.length === 0}>
					<p class={s.hint}>{t("browserTab.design.empty", "Click Pick, then click an element on the page.")}</p>
				</Show>
				<For each={props.view.cards}>
					{(card) => (
						<div class={s.card} data-testid="design-card">
							<div class={s.cardHead}>
								<code class={s.selector} title={card.selector}>
									{card.selector || card.tag}
								</code>
								<Button
									shape="icon"
									variant="ghost"
									size="compact"
									aria-label={t("browserTab.design.remove", "Remove card")}
									onClick={() => void run({ op: "remove", id: card.id })}
								>
									×
								</Button>
							</div>
							<Textarea
								autoGrow
								value={card.comment}
								placeholder={t("browserTab.design.comment", "What should change?")}
								aria-label={t("browserTab.design.comment", "What should change?")}
								onChange={(e) => void run({ op: "comment", id: card.id, comment: e.currentTarget.value })}
							/>
						</div>
					)}
				</For>
			</div>
			<Show when={props.view.cards.length > 0}>
				<div class={s.footer}>
					<Show
						when={agents().length > 0}
						fallback={<p class={s.hint}>{t("browserTab.design.noAgent", "No agent is running in this repository.")}</p>}
					>
						<Select
							compact
							aria-label={t("browserTab.design.agent", "Send to")}
							value={agent()}
							onChange={(e) => setAgent(e.currentTarget.value)}
						>
							<For each={agents()}>{(row) => <option value={row.sessionId}>{row.label}</option>}</For>
						</Select>
						<Button variant="primary" disabled={!agent()} onClick={send}>
							{t("browserTab.design.send", "Send to agent")}
						</Button>
					</Show>
					<Show when={sendError() || props.error}>
						<p class={s.error} role="alert">
							{sendError() || props.error}
						</p>
					</Show>
				</div>
			</Show>
			<Show when={props.error && props.view.cards.length === 0}>
				<p class={s.error} role="alert">
					{props.error}
				</p>
			</Show>
		</aside>
	);
};
