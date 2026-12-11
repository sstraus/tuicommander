import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { GrokUsageApiResponse } from "../../features/grokUsage";
import { t } from "../../i18n";
import { providerQuotaStore, type QuotaView, quotaWindowLeft } from "../../stores/providerQuota";
import { formatUsageTime } from "../../utils/sessionUsageFormatting";
import { formatTimeUntil } from "../../utils/time";
import { Button } from "../ui";
import s from "./StatusBar.module.css";

const PROVIDER_NAMES: Record<string, string> = {
	anthropic: "Claude",
	"openai-codex": "Codex",
	openai: "OpenAI",
	gemini: "Gemini",
	xai: "Grok",
};

/** The agent that holds the credential; the same provider can appear under several. */
const OWNER_NAMES: Record<string, string> = {
	ego: "ego",
	"claude-code": "Claude Code",
	"codex-cli": "Codex CLI",
	"grok-cli": "Grok CLI",
};

const MONEY: Intl.NumberFormatOptions = { minimumFractionDigits: 2, maximumFractionDigits: 2 };

function prepaid(view: QuotaView): string | null {
	const detail = view.snapshot?.detail;
	if (detail?.provider !== "grok") return null;
	const value = (detail.response as GrokUsageApiResponse)?.config?.prepaid_balance?.val;
	return typeof value === "number" && Number.isFinite(value) ? value.toLocaleString(undefined, MONEY) : null;
}

/** Reported credits with two decimals; a value that is not a number is shown as reported. */
function formatCredits(raw: string | null | undefined): string | null {
	const text = raw?.trim();
	if (!text) return null;
	const value = Number(text);
	return Number.isFinite(value) ? value.toLocaleString(undefined, MONEY) : text;
}

export function QuotaOverview(props: {
	sessionId?: string;
	agent?: string;
	dashboard?: () => void;
	panelRef: (el: HTMLElement) => void;
}) {
	// Relative times ("in 48m", "reset 2h ago") stay correct while the popover is open.
	const [now, setNow] = createSignal(Date.now());
	onMount(() => {
		const timer = setInterval(() => setNow(Date.now()), 60_000);
		onCleanup(() => clearInterval(timer));
	});
	const accounts = createMemo(() => providerQuotaStore.overview(props.sessionId, props.agent, now()));
	return (
		<section ref={props.panelRef} id="quota-overview" class={s.quotaOverview} aria-labelledby="quota-overview-title">
			<header>
				<h2 id="quota-overview-title">{t("statusBar.quotaTitle", "Remaining quota and credits")}</h2>
			</header>
			<div class={s.quotaAccounts}>
				<For each={accounts()} fallback={<p>{t("statusBar.quotaEmpty", "No account quota data yet.")}</p>}>
					{({ view, active, accountNumber }) => {
						const { key, snapshot, state } = view;
						const balance = prepaid(view);
						const credits = formatCredits(snapshot?.credits);
						const checked = snapshot && formatUsageTime(snapshot.observed_at_ms);
						const lastChecked = checked
							? t("statusBar.quotaLastChecked", "Last checked {time}", { time: checked })
							: "";
						const stale = state !== "fresh" && !!snapshot;
						const isCodex = key.owner === "ego" && key.provider === "openai" && !!snapshot?.account;
						const name = isCodex ? "Codex" : (PROVIDER_NAMES[key.provider] ?? key.provider);
						const identity = accountNumber
							? t("statusBar.quotaAccountNumber", "Account {number}", { number: String(accountNumber) })
							: (key.profile ?? key.credential.split(/[/\\]/).filter(Boolean).at(-1));
						const who = [
							snapshot?.plan,
							t("statusBar.quotaVia", "via {agent}", { agent: OWNER_NAMES[key.owner] ?? key.owner }),
							identity,
						]
							.filter(Boolean)
							.join(" · ");
						const inUse = (
							<Show when={active}>
								<span class={s.quotaBadge} data-tone="accent">
									{t("statusBar.quotaActive", "In use")}
								</span>
							</Show>
						);
						if (!snapshot) {
							const [message, tone] =
								state === "auth_invalid"
									? [t("statusBar.quotaSignIn", "Sign-in needs attention"), "error"]
									: state === "backoff"
										? [t("statusBar.quotaRetry", "Temporarily unavailable"), "muted"]
										: [t("statusBar.quotaUnavailable", "Quota unavailable"), "muted"];
							return (
								<div class={s.quotaStatus}>
									<span class={s.quotaDot} data-tone={tone} aria-hidden="true" />
									<span class={s.quotaWho}>
										<strong>{name}</strong> <small>{who}</small>
									</span>
									{inUse}
									<small data-tone={tone}>{message}</small>
								</div>
							);
						}
						return (
							<div class={s.quotaAccount} data-stale={stale}>
								<div class={s.quotaHead}>
									<span class={s.quotaWho} title={stale ? undefined : lastChecked}>
										<strong>{name}</strong> <small>{who}</small>
									</span>
									<Show when={credits}>
										<span class={s.quotaAmount}>
											{t("statusBar.quotaCredits", "Credits")} <strong>{credits}</strong>
										</span>
									</Show>
									<Show when={balance !== null}>
										<span class={s.quotaAmount}>
											{t("statusBar.quotaBalance", "Prepaid")} <strong>{balance}</strong>
										</span>
									</Show>
									<Show when={stale}>
										<span class={s.quotaBadge} data-tone="warning" title={lastChecked}>
											{t("statusBar.quotaStaleBadge", "Stale · {age}", {
												age: formatTimeUntil(now() - snapshot.observed_at_ms),
											})}
										</span>
									</Show>
									{inUse}
								</div>
								<Show when={snapshot.windows.length}>
									<div class={s.quotaWindows}>
										<For each={snapshot.windows}>
											{(window) => {
												const label = [window.label, window.model].filter(Boolean).join(" · ");
												const resetAt = window.resets_at ? Date.parse(window.resets_at) : Number.NaN;
												const absolute = window.resets_at ? formatUsageTime(window.resets_at) : null;
												const left = () => quotaWindowLeft(window, now());
												const level = () => {
													const value = left();
													return value === null ? "unknown" : value <= 0 ? "empty" : value <= 30 ? "low" : "ok";
												};
												const until = () => {
													if (!Number.isFinite(resetAt)) return "";
													const delta = resetAt - now();
													return delta < 0
														? t("statusBar.quotaResetPassed", "reset {time} ago", { time: formatTimeUntil(-delta) })
														: t("statusBar.quotaResetIn", "in {time}", { time: formatTimeUntil(delta) });
												};
												return (
													<div class={s.quotaWindow} data-level={level()}>
														<span class={s.quotaLabel} title={label}>
															{label}
														</span>
														<div class={s.quotaTrack} aria-hidden="true">
															<span style={{ width: `${left() ?? 100}%` }} />
														</div>
														<span
															class={s.quotaPercent}
															title={
																left() === null
																	? undefined
																	: t("statusBar.quotaLeft", "{percent}% left", {
																			percent: String(Math.round(left() ?? 0)),
																		})
															}
														>
															{left() === null ? "—" : `${Math.round(left() ?? 0)}%`}
														</span>
														<span
															class={s.quotaUntil}
															title={
																absolute ? t("statusBar.quotaReset", "Resets {time}", { time: absolute }) : undefined
															}
														>
															{until()}
														</span>
													</div>
												);
											}}
										</For>
									</div>
								</Show>
							</div>
						);
					}}
				</For>
			</div>
			<Show when={props.dashboard}>
				<footer>
					<Button onClick={() => props.dashboard?.()}>{t("statusBar.quotaDashboard", "Open dashboard")}</Button>
				</footer>
			</Show>
		</section>
	);
}
