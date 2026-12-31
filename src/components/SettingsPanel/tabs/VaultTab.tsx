import { type Component, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../../i18n";
import { invoke } from "../../../invoke";
import type { VaultOverview } from "../../../types/vault";
import { lastUseLabel } from "../../../utils/vaultText";
import { Button } from "../../ui/Button";
import { CopyText } from "../../ui/CopyText";
import { StatusBadge } from "../../ui/StatusBadge";
import s from "../Settings.module.css";
import { EmptyState, SettingPageHeader, StatusSummary } from "../SettingsPrimitives";
import cards from "../SettingsPrimitives.module.css";
import vault from "./VaultTab.module.css";

const UNREADABLE: VaultOverview = { readable: false, keys: [] };

/** Names only. Every change happens in the private native window. */
export const VaultTab: Component = () => {
	const [overview, setOverview] = createSignal<VaultOverview>();
	const [error, setError] = createSignal("");
	const [managing, setManaging] = createSignal(false);
	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	const refresh = async () => {
		const next = await invoke<VaultOverview>("vault_overview").catch(() => UNREADABLE);
		if (!disposed) setOverview(next);
	};
	onMount(() => void refresh());

	/** Resolves when the person closes the window. */
	const manage = async (add: boolean) => {
		setManaging(true);
		setError("");
		try {
			await invoke("vault_open", { add });
		} catch (cause) {
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			setManaging(false);
			await refresh();
		}
	};
	const unreadable = () => t("vault.unreadable", "Vault cannot be read");
	const damaged = () => overview()?.keys.filter((key) => key.damaged) ?? [];
	const empty = () => overview()?.readable && overview()?.keys.length === 0;

	return (
		<div class={s.section}>
			<SettingPageHeader
				title="Vault"
				breadcrumb="Integrations / Vault"
				actions={
					<Show when={overview() && !empty()}>
						<Button
							data-non-setting="Opens the private vault window; keys never pass through Settings"
							disabled={managing() || !overview()?.readable}
							onClick={() => void manage(false)}
						>
							{t("vault.manage", "Manage vault")}
						</Button>
					</Show>
				}
			/>
			<Show when={overview()?.readable === false}>
				<StatusSummary
					label={unreadable()}
					tone="error"
					source={t(
						"vault.unreadableHint",
						"The key store is locked, refused access or holds damaged data. The app log names the reason.",
					)}
					actions={
						<Button data-non-setting="Reads the key names again" onClick={() => void refresh()}>
							{t("vault.retry", "Try again")}
						</Button>
					}
				/>
			</Show>
			<Show when={damaged().length}>
				<StatusSummary
					label={
						damaged().length === 1
							? t("vault.damagedKey", "1 damaged key")
							: t("vault.damagedKeys", "{count} damaged keys", { count: String(damaged().length) })
					}
					tone="error"
					details={
						<p class={cards.source}>
							<For each={damaged()}>
								{(key, index) => (
									<>
										{index() > 0 && ", "}
										<CopyText text={key.name} data-non-setting="Copies the name of the damaged key, never a value" />
									</>
								)}
							</For>{" "}
							{damaged().length === 1
								? t(
										"vault.damagedHint",
										"cannot be read. Agents cannot use any saved key until you replace or delete it in Manage vault.",
									)
								: t(
										"vault.damagedHintMany",
										"cannot be read. Agents cannot use any saved key until you replace or delete them in Manage vault.",
									)}
						</p>
					}
				/>
			</Show>
			<Show when={empty()}>
				<EmptyState
					title={t("vault.empty", "No keys")}
					description=""
					action={
						<Button
							variant="primary"
							data-non-setting="Opens the private vault window; keys never pass through Settings"
							disabled={managing()}
							onClick={() => void manage(true)}
						>
							{t("vault.add", "Add key")}
						</Button>
					}
				/>
			</Show>
			<Show when={overview()?.keys.length}>
				<section class={cards.card}>
					<table class={vault.table}>
						<thead>
							<tr>
								<th>{t("vault.name", "Name")}</th>
								<th>{t("vault.lastUse", "Last use")}</th>
							</tr>
						</thead>
						<tbody>
							<For each={overview()?.keys}>
								{(key) => (
									<tr>
										<td class={vault.name}>{key.name}</td>
										<td>
											{key.damaged ? (
												<StatusBadge label={t("vault.damaged", "Damaged")} variant="error" />
											) : (
												lastUseLabel(key.last_use_ms, key.created_ms)
											)}
										</td>
									</tr>
								)}
							</For>
						</tbody>
					</table>
				</section>
			</Show>
			<Show when={error()}>
				<p role="alert" class={s.warning}>
					{error()}
				</p>
			</Show>
		</div>
	);
};
