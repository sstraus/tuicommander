import { type Component, createResource, For, Show } from "solid-js";
import { t } from "../../i18n";
import { egoCli } from "../../services/egoCli";
import { startEgoLogin } from "../../services/egoLogin";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import type { AcpSessionConfigOption } from "../../types/acp";
import { Button } from "../ui/Button";

/** The provider of an ego model reference (`provider/name`), or undefined without one. */
export function providerOfModel(model: string | undefined): string | undefined {
	const slash = model?.indexOf("/") ?? -1;
	return model && slash > 0 ? model.slice(0, slash) : undefined;
}

/** The provider of the session's ego model, or undefined before a model is chosen. */
export function modelProvider(options: AcpSessionConfigOption[]): string | undefined {
	const model = options.find((option) => option.configId === "model");
	return model?.type === "select" ? providerOfModel(model.currentValue) : undefined;
}

/**
 * After an ego provider failure, offer Renew for each account of the failed
 * session's provider that ego itself reports expired (`ego auth status --json`).
 * The failure text is never read: the offer appears only when ego's own status
 * says an account's access expired, and it disappears once a renewal makes
 * that status change.
 */
export const EgoRenewOffer: Component<{ provider: string }> = (props) => {
	const [providers, { refetch }] = createResource(() =>
		egoCli.providers(false).catch((error) => {
			appLogger.warn("ai-chat", "ego account status unavailable after a provider failure", error);
			return null;
		}),
	);

	const expired = () =>
		(providers()?.providers ?? [])
			.filter((provider) => provider.name === props.provider)
			.flatMap((provider) =>
				provider.accounts
					.filter((account) => account.state === "expired")
					.map((account) => ({ provider: provider.name, number: String(account.number), account: account.number })),
			);

	const renew = (provider: string, account: number) => {
		try {
			startEgoLogin(provider, () => void refetch(), { account, renew: true });
		} catch (error) {
			toastsStore.add("ego login", String(error), "error");
		}
	};

	return (
		<Show when={expired().length > 0}>
			<div role="group" aria-label={t("aiChat.egoRenew.group", "Expired ego access")}>
				<For each={expired()}>
					{(item) => (
						<div>
							{t(
								"aiChat.egoRenew.note",
								"ego reports that the access of {provider} account {number} expired. ego refreshes it on its next run; renew if this failure repeats. ",
								{ provider: item.provider, number: item.number },
							)}
							<Button type="button" onClick={() => renew(item.provider, item.account)}>
								{t("aiChat.egoRenew.button", "Renew {provider} account {number}", {
									provider: item.provider,
									number: item.number,
								})}
							</Button>
						</div>
					)}
				</For>
			</div>
		</Show>
	);
};
