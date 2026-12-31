import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { GrokUsageApiResponse } from "../../features/grokUsage";
import { t } from "../../i18n";
import { egoAccessExpiredHint, egoAccessExpiredLabel } from "../../services/egoLogin";
import { providerQuotaStore, type QuotaView } from "../../stores/providerQuota";
import { formatUsageTime } from "../../utils/sessionUsageFormatting";
import { formatTimeUntil } from "../../utils/time";
import { Button, SegmentedControl } from "../ui";
import { QuotaRenew } from "./QuotaRenew";
import { QuotaWindowRow } from "./QuotaWindowRow";
import s from "./StatusBar.module.css";

const PROVIDER_NAMES: Record<string, string> = {
	anthropic: "Claude",
	"openai-codex": "Codex",
	openai: "OpenAI",
	gemini: "Gemini",
	google: "Gemini",
	xai: "Grok",
};

/** The agent that holds the credential; the same provider can appear under several. */
const OWNER_NAMES: Record<string, string> = {
	ego: "ego",
	"claude-code": "Claude Code",
	"codex-cli": "Codex CLI",
	"grok-cli": "Grok CLI",
};

/** ego refreshes its own expired access, so its rows reuse the Settings wording instead of the generic owner text. */
function egoExpired(view: QuotaView): boolean {
	return view.key.owner === "ego" && view.reason_code === "credential_expired";
}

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
	const [now, setNow] = createSignal(Date.now());
	const [scope, setScope] = createSignal<"used" | "all">("used");
	const [checking, setChecking] = createSignal<string | null>(null);
	const [refreshFeedback, setRefreshFeedback] = createSignal<{ key: string; message: string } | null>(null);
	onMount(() => {
		const timer = setInterval(() => setNow(Date.now()), 60_000);
		onCleanup(() => clearInterval(timer));
	});
	const inventory = createMemo(() => providerQuotaStore.overview(props.sessionId, props.agent, now()));
	const used = createMemo(() => inventory().filter(({ view }) => view.used_this_launch));
	const accounts = createMemo(() => (scope() === "all" ? inventory() : used()));
	async function check(view: QuotaView) {
		const key = JSON.stringify(view.key);
		setChecking(key);
		setRefreshFeedback(null);
		try {
			const result = await providerQuotaStore.refreshKey(view.key);
			setRefreshFeedback({
				key,
				message: result.message ?? result.reason ?? t("statusBar.quotaChecked", "Quota check complete."),
			});
		} catch (error) {
			setRefreshFeedback({ key, message: String(error) });
		} finally {
			setChecking(null);
		}
	}
	const dashboardName = () =>
		OWNER_NAMES[
			props.agent === "claude"
				? "claude-code"
				: props.agent === "codex"
					? "codex-cli"
					: props.agent === "grok"
						? "grok-cli"
						: (props.agent ?? "")
		] ??
		props.agent ??
		"";
	return (
		<section ref={props.panelRef} id="quota-overview" class={s.quotaOverview} aria-labelledby="quota-overview-title">
			<header>
				<h2 id="quota-overview-title">{t("statusBar.quotaTitle", "Remaining quota and credits")}</h2>
				<SegmentedControl
					options={[
						{
							id: "used",
							label: t("statusBar.quotaUsedScope", "Used since launch {count}", { count: String(used().length) }),
						},
						{
							id: "all",
							label: t("statusBar.quotaAllScope", "All configured {count}", { count: String(inventory().length) }),
						},
					]}
					value={scope()}
					onChange={setScope}
					aria-label={t("statusBar.quotaScope", "Accounts to show")}
				/>
			</header>
			<div class={s.quotaAccounts}>
				<For
					each={accounts()}
					fallback={
						<p class={s.quotaReason}>
							{t(
								"statusBar.quotaUsedEmpty",
								"No accounts used since launch. Choose All configured to inspect an account.",
							)}
						</p>
					}
				>
					{({ view, active, accountNumber }) => {
						const { key, snapshot } = view;
						const balance = prepaid(view);
						const credits = formatCredits(snapshot?.credits);
						const stale = () =>
							!!snapshot && (view.state !== "fresh" || (view.fresh_until_ms != null && now() >= view.fresh_until_ms));
						const isCodex = key.owner === "ego" && key.provider === "openai" && !!snapshot?.account;
						const name = isCodex ? "Codex" : (PROVIDER_NAMES[key.provider] ?? key.provider);
						const identity = accountNumber
							? t("statusBar.quotaAccountNumber", "Account {number}", { number: String(accountNumber) })
							: (key.connection ?? key.profile ?? key.credential.split(/[/\\]/).filter(Boolean).at(-1));
						const owners = [
							...new Set((view.aliases ?? [view]).map((alias) => OWNER_NAMES[alias.key.owner] ?? alias.key.owner)),
						].join(" + ");
						const who = [snapshot?.plan, t("statusBar.quotaVia", "via {agent}", { agent: owners }), identity]
							.filter(Boolean)
							.join(" · ");
						const status = () =>
							egoExpired(view)
								? egoAccessExpiredLabel()
								: view.reason_code === "credential_expired"
									? t("statusBar.quotaExpired", "Login expired")
									: view.reason_code === "api_key"
										? t("statusBar.quotaApiKey", "API key")
										: view.reason_code === "no_quota_source"
											? t("statusBar.quotaNoSource", "No quota source")
											: view.state === "auth_invalid"
												? t("statusBar.quotaAccessRejected", "Access rejected")
												: view.state === "backoff"
													? t("statusBar.quotaRetry", "Temporarily unavailable")
													: !view.used_this_launch
														? t("statusBar.quotaUnused", "Not used since launch")
														: stale()
															? t("statusBar.quotaOld", "Old reading")
															: "";
						const tone =
							(view.reason_code === "credential_expired" && !egoExpired(view)) || view.state === "auth_invalid"
								? "error"
								: "muted";
						return (
							<div class={s.quotaAccount} data-stale={stale()}>
								<div class={s.quotaHead}>
									<span class={s.quotaWho} title={who}>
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
									<Show when={active}>
										<span class={s.quotaBadge} data-tone="accent">
											{t("statusBar.quotaThisTerminal", "This terminal")}
										</span>
									</Show>
									<Show when={status()}>
										<span class={s.quotaBadge} data-tone={tone}>
											{status()}
										</span>
									</Show>
								</div>
								<Show when={snapshot}>
									{(value) => {
										const snapshot = value();
										return (
											<>
												<Show when={snapshot.windows.length}>
													<div class={s.quotaWindows}>
														<For each={snapshot.windows}>
															{(window) => (
																<QuotaWindowRow
																	window={window}
																	label={[window.label, window.model].filter(Boolean).join(" · ")}
																	now={now()}
																/>
															)}
														</For>
													</div>
												</Show>
												<p class={s.quotaMeta}>
													{t("statusBar.quotaObserved", "Observed {time} · {age} ago", {
														time: formatUsageTime(snapshot.observed_at_ms) ?? "",
														age: formatTimeUntil(now() - snapshot.observed_at_ms),
													})}
												</p>
												<Show
													when={
														key.provider === "anthropic" &&
														!snapshot.windows.some((window) => window.kind === "five_hour")
													}
												>
													<p class={s.quotaMeta}>
														{t("statusBar.quotaFiveHourMissing", "5-hour window not reported by the provider")}
													</p>
												</Show>
											</>
										);
									}}
								</Show>
								<Show when={view.message || view.reason || !snapshot}>
									<p class={s.quotaReason} data-tone={tone}>
										{(egoExpired(view) ? egoAccessExpiredHint() : view.message) ??
											view.reason ??
											t(
												"statusBar.quotaNoReading",
												"No quota reading yet. Unused accounts are not automatically refreshed.",
											)}
									</p>
								</Show>
								<For each={view.aliases ?? []}>
									{(alias) => (
										<Show
											when={
												alias.message &&
												alias.reason_code !== "not_read" &&
												JSON.stringify(alias.key) !== JSON.stringify(view.key)
											}
										>
											<p class={s.quotaReason}>
												{OWNER_NAMES[alias.key.owner] ?? alias.key.owner}:{" "}
												{egoExpired(alias) ? egoAccessExpiredHint() : alias.message}
											</p>
										</Show>
									)}
								</For>
								<QuotaRenew view={view} />
								<Show when={view.last_attempt_ms}>
									<p class={s.quotaMeta}>
										{t("statusBar.quotaAttempt", "Last attempt {time}", {
											time: formatUsageTime(view.last_attempt_ms ?? 0) ?? "",
										})}
									</p>
								</Show>
								<Show when={view.retry_at_ms}>
									<p class={s.quotaMeta}>
										{t("statusBar.quotaRetryAt", "Retry after {time}", {
											time: formatUsageTime(view.retry_at_ms ?? 0) ?? "",
										})}
									</p>
								</Show>
								<Show
									when={
										!view.used_this_launch &&
										view.reason_code !== "api_key" &&
										view.reason_code !== "no_quota_source" &&
										view.reason_code !== "credential_missing"
									}
								>
									<div>
										<Button size="compact" disabled={checking() !== null} onClick={() => void check(view)}>
											{checking() === JSON.stringify(view.key)
												? t("statusBar.quotaChecking", "Checking…")
												: t("statusBar.quotaCheckNow", "Check now")}
										</Button>
									</div>
								</Show>
								<Show when={refreshFeedback()?.key === JSON.stringify(view.key)}>
									<p class={s.quotaReason} role="status">
										{refreshFeedback()?.message}
									</p>
								</Show>
							</div>
						);
					}}
				</For>
			</div>
			<footer>
				<span class={s.quotaMeta}>
					{t("statusBar.quotaUsedDefinition", "Used = bound to a session since TUIC started.")}
				</span>
				<Show when={props.dashboard}>
					<Button onClick={() => props.dashboard?.()}>
						{t("statusBar.quotaNamedDashboard", "Open {agent} dashboard", { agent: dashboardName() })}
					</Button>
				</Show>
			</footer>
		</section>
	);
}
