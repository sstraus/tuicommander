import { createEffect, createResource, Index, onCleanup, Show, Suspense } from "solid-js";
import { t } from "../../i18n";
import { egoCli } from "../../services/egoCli";
import { settingsRefresh } from "../../services/settingsRefresh";
import { acpTranscript } from "../../stores/acpTranscript";
import { isAcpConfigured } from "../../utils/acpAvailability";
import { Button } from "../ui/Button";
import s from "./AIChatPanel.module.css";

export function SetupChecklist(props: {
	active: boolean;
	executable: string;
	configureEgo?: () => void;
	chooseProvider?: () => void;
	signIn?: (provider: string, done: () => void) => void;
}) {
	const configured = () => isAcpConfigured(props.executable);
	const configureFirst = () => t("aiChat.setup.configureFirst", "Configure ego first");
	const [providers, { refetch }] = createResource(
		() => props.active && !acpTranscript.hasSuccessfulReply() && configured() && props.executable.trim(),
		async () => {
			try {
				return await egoCli.providers(false);
			} catch {
				return null;
			}
		},
	);
	createEffect(() => {
		if (props.active && configured() && !acpTranscript.hasSuccessfulReply()) {
			const reload = () => void refetch();
			window.addEventListener("focus", reload);
			onCleanup(() => window.removeEventListener("focus", reload));
			onCleanup(
				settingsRefresh.register({
					section: "ego",
					read: async () => {
						await refetch();
					},
					apply: () => undefined,
				}),
			);
		}
	});
	const model = () => providers()?.defaultModel;
	const selected = () => providers()?.providers.find((provider) => provider.models.some((m) => m.slug === model()));
	const credential = () => selected()?.credential.state;
	const connected = () => credential() === "stored" || credential() === "expired";
	const rows = () => [
		{
			label: t("aiChat.setup.runtime", "ego executable"),
			ready: configured(),
			detail: configured()
				? t("general.hint.egoConfigured", "Configured at {path}", { path: props.executable.trim() })
				: props.configureEgo
					? t("aiChat.setup.notConfigured", "Not configured. Configure ego on the host in General Settings")
					: t("aiChat.setup.runtimeMissing", "Not configured. Configure ego on the host"),
			action: props.configureEgo,
			button: t("aiChat.setup.configureEgo", "Configure ego"),
		},
		{
			label: t("aiChat.setup.model", "Provider and model"),
			ready: Boolean(selected()),
			detail: !configured()
				? configureFirst()
				: (selected() ? model() : providers()?.diagnostic || model()) ||
					(providers() && !props.chooseProvider
						? t("aiChat.setup.providerOnHost", "Choose a provider in Settings → AI Chat on the host")
						: t("aiChat.setup.noModel", "No default model selected")),
			action: providers() ? props.chooseProvider : undefined,
			button: t("aiChat.setup.chooseProvider", "Choose provider"),
		},
		{
			label: t("aiChat.setup.signIn", "Sign-in"),
			ready: connected(),
			detail: !configured()
				? configureFirst()
				: connected()
					? t("aiChat.setup.signedIn", "Credential available")
					: credential() === "missing"
						? props.signIn
							? t("aiChat.setup.signInRequired", "A credential is required")
							: t("aiChat.setup.signInOnHost", "Sign in from Settings → AI Chat on the host")
						: selected()
							? t("aiChat.setup.signInUnavailable", "Credential status unavailable")
							: t("aiChat.setup.chooseFirst", "Choose a provider first"),
			action: selected() && props.signIn ? () => props.signIn?.(selected()!.name, () => void refetch()) : undefined,
			button: t("aiChat.setup.signInAction", "Sign in"),
		},
	];
	return (
		<Show when={props.active && !acpTranscript.hasSuccessfulReply()}>
			<section class={s.setupChecklist} aria-label={t("aiChat.setup.title", "Set up AI Chat")}>
				<h3>{t("aiChat.setup.title", "Set up AI Chat")}</h3>
				<Suspense fallback={<p role="status">{t("aiChat.setup.loading", "Checking providers…")}</p>}>
					<ol>
						<Index each={rows()}>
							{(row) => (
								<li>
									<div>
										<strong>
											{row().label}
											{row().ready ? " ✓" : ""}
										</strong>
										<br />
										{row().detail}
									</div>
									<Show when={!row().ready && row().action}>
										<Button type="button" onClick={() => row().action?.()}>
											{row().button}
										</Button>
									</Show>
								</li>
							)}
						</Index>
					</ol>
					<Show when={connected()}>
						<p>{t("aiChat.setup.firstMessage", "Send a message to check your setup.")}</p>
					</Show>
				</Suspense>
			</section>
		</Show>
	);
}
