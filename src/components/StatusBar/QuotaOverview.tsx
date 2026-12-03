import { createMemo, For, Show } from "solid-js";
import type { GrokUsageApiResponse } from "../../features/grokUsage";
import { t } from "../../i18n";
import { providerQuotaStore, type QuotaView } from "../../stores/providerQuota";
import { formatUsageTime } from "../../utils/sessionUsageFormatting";
import { Button } from "../ui";
import s from "./StatusBar.module.css";

const PROVIDER_NAMES: Record<string, string> = {
	anthropic: "Claude",
	"openai-codex": "Codex",
	openai: "OpenAI",
	gemini: "Gemini",
	xai: "Grok",
};

function prepaid(view: QuotaView): string | null {
	const detail = view.snapshot?.detail;
	if (detail?.provider !== "grok") return null;
	const value = (detail.response as GrokUsageApiResponse)?.config?.prepaid_balance?.val;
	return typeof value === "number" && Number.isFinite(value)
		? value.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })
		: null;
}

export function QuotaOverview(props: {
	sessionId?: string;
	agent?: string;
	dashboard?: () => void;
	panelRef: (el: HTMLElement) => void;
}) {
	const accounts = createMemo(() => providerQuotaStore.overview(props.sessionId, props.agent));
	return (
		<section ref={props.panelRef} id="quota-overview" class={s.quotaOverview} aria-labelledby="quota-overview-title">
			<header>
				<h2 id="quota-overview-title">{t("statusBar.quotaTitle", "Remaining quota and credits")}</h2>
			</header>
			<div class={s.quotaAccounts}>
				<For each={accounts()} fallback={<p>{t("statusBar.quotaEmpty", "No account quota data yet.")}</p>}>
					{({ view, active }, index) => {
						const { key, snapshot, state } = view;
						const balance = prepaid(view);
						const credits = snapshot?.credits?.trim();
						const checked = snapshot && formatUsageTime(snapshot.observed_at_ms);
						const isCodex = key.owner === "ego" && key.provider === "openai" && !!snapshot?.account;
						const name = isCodex ? "Codex" : (PROVIDER_NAMES[key.provider] ?? key.provider);
						const identity = () => {
							if (!key.connection) return key.profile ?? key.credential.split(/[/\\]/).filter(Boolean).at(-1);
							const siblings = accounts()
								.slice(0, index() + 1)
								.filter(
									({ view: other }) =>
										other.key.owner === key.owner && other.key.provider === key.provider && other.key.connection,
								);
							return t("statusBar.quotaAccountNumber", "Account {number}", { number: String(siblings.length) });
						};
						const unavailable =
							state === "auth_invalid"
								? t("statusBar.quotaSignIn", "Sign-in needs attention")
								: state === "backoff"
									? t("statusBar.quotaRetry", "Temporarily unavailable")
									: t("statusBar.quotaUnavailable", "Quota unavailable");
						return (
							<div class={s.quotaAccount}>
								<div class={s.quotaLine}>
									<span>
										<strong>{name}</strong> <small>{[snapshot?.plan, identity()].filter(Boolean).join(" · ")}</small>
									</span>
									<Show when={active}>
										<span class={s.quotaActive}>{t("statusBar.quotaActive", "In use")}</span>
									</Show>
								</div>
								<For each={snapshot?.windows}>
									{(window) => {
										const left = Math.max(0, Math.min(100, 100 - window.used_percent));
										const reset = window.resets_at && formatUsageTime(window.resets_at);
										return (
											<div class={s.quotaWindow}>
												<div class={s.quotaLine}>
													<span>{[window.label, window.model].filter(Boolean).join(" · ")}</span>
													<strong>
														{t("statusBar.quotaLeft", "{percent}% left", { percent: String(Math.round(left)) })}
													</strong>
												</div>
												<div class={s.quotaTrack} aria-hidden="true">
													<span data-low={left <= 30} style={{ width: `${left}%` }} />
												</div>
												<Show when={reset}>
													{(at) => <small>{t("statusBar.quotaReset", "Resets {time}", { time: at() })}</small>}
												</Show>
											</div>
										);
									}}
								</For>
								<Show when={credits}>
									<div class={s.quotaLine}>
										<span>{t("statusBar.quotaCredits", "Credits remaining")}</span>
										<strong>{credits}</strong>
									</div>
								</Show>
								<Show when={balance !== null}>
									<div class={s.quotaLine}>
										<span>{t("statusBar.quotaBalance", "Prepaid balance")}</span>
										<strong>{balance}</strong>
									</div>
								</Show>
								<Show when={snapshot && !credits && balance === null}>
									<small>{t("statusBar.quotaBalanceUnknown", "Balance not reported")}</small>
								</Show>
								<small>
									{state !== "fresh" && (snapshot ? t("statusBar.quotaStale", "Last known data") : unavailable)}
									{checked &&
										`${state === "fresh" ? "" : " · "}${t("statusBar.quotaChecked", "Checked {time}", { time: checked })}`}
								</small>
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
