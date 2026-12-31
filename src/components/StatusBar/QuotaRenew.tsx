import { For, Show } from "solid-js";
import { t } from "../../i18n";
import { startEgoLogin } from "../../services/egoLogin";
import { appLogger } from "../../stores/appLogger";
import { providerQuotaStore, type QuotaView } from "../../stores/providerQuota";
import { toastsStore } from "../../stores/toasts";
import { Button } from "../ui";

/**
 * Renew for each ego source of a quota row whose access ego reports expired.
 * Secondary, as in Settings: ego refreshes expired access itself; Renew is the fallback.
 *
 * A canonical row can stand for one account seen by several owners, so each
 * ego alias is targeted with its own provider and account number, never the
 * representative's. The alias is read again after the login command exits.
 */
export function QuotaRenew(props: { view: QuotaView }) {
	const expired = () =>
		(props.view.aliases ?? [props.view]).filter(
			(alias) =>
				alias.key.owner === "ego" &&
				alias.reason_code === "credential_expired" &&
				Number.isSafeInteger(alias.account_number) &&
				(alias.account_number ?? 0) > 0,
		);
	const renew = (alias: QuotaView) => {
		const account = alias.account_number ?? 0;
		try {
			startEgoLogin(
				alias.key.provider,
				() =>
					void providerQuotaStore
						.refreshKey(alias.key)
						.catch((error) => appLogger.warn("app", "Quota refresh after ego renew failed", error)),
				{ account, renew: true },
			);
		} catch (error) {
			toastsStore.add("ego login", String(error), "error");
		}
	};
	return (
		<Show when={expired().length > 0}>
			<div>
				<For each={expired()}>
					{(alias) => (
						<Button size="compact" onClick={() => renew(alias)}>
							{t("statusBar.quotaRenew", "Renew account {number}", { number: String(alias.account_number) })}
						</Button>
					)}
				</For>
			</div>
		</Show>
	);
}
