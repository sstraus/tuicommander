import { For, Show } from "solid-js";
import { t } from "../../i18n";
import { customMods } from "../../plugins/customMods";
import { openLocalPath } from "../../utils/openUrl";
import { ConfirmDialog } from "../ConfirmDialog";
import { Button } from "../ui/Button";
import { Switch } from "../ui/Switch";
import { ListRow, SectionCard } from "./SettingsPrimitives";

export function CustomModReview() {
	return (
		<Show when={customMods.reviewTarget()} keyed>
			{(file) => (
				<ConfirmDialog
					visible
					title={`${t("settings.customModsReview", "Review custom mod")}: ${file.name}`}
					message={t("settings.customModsAccess", "Approved mods run with full plugin host access.")}
					confirmLabel={t("settings.customModsApprove", "Approve…")}
					discardLabel={t("settings.customModsReject", "Reject")}
					defaultButton="cancel"
					onClose={customMods.closeReview}
					onConfirm={() => void customMods.approve(file)}
					onDiscard={() => customMods.reject(file)}
				>
					<pre
						style={{ "white-space": "pre-wrap", "overflow-wrap": "anywhere", "max-height": "45vh", overflow: "auto" }}
					>
						{customMods.reviewText()}
					</pre>
				</ConfirmDialog>
			)}
		</Show>
	);
}

export function CustomModsSection() {
	return (
		<SectionCard
			title={t("settings.customMods", "Custom")}
			description={t("settings.customModsDescription", "Single-file JavaScript and CSS mods for this desktop.")}
			headingActions={
				<Button
					data-non-setting="Open the custom mods folder"
					disabled={!customMods.inventory().path}
					onClick={() => openLocalPath(customMods.inventory().path)}
				>
					{t("settings.customModsOpenFolder", "Open folder")}
				</Button>
			}
		>
			<For
				each={customMods.inventory().mods}
				fallback={<p>{t("settings.customModsEmpty", "No custom mods found.")}</p>}
			>
				{(file) => {
					const running = () => customMods.runtime().get(file.id);
					const rejected = () => customMods.rejected().get(file.id) === file.sha256;
					const status = () => {
						if (file.error) return file.error;
						if (file.pendingApproval) {
							if (rejected()) return t("settings.customModsRejected", "Change rejected");
							return running()?.loaded
								? t("settings.customModsPendingPrevious", "Update pending; previous version loaded")
								: t("settings.customModsPending", "Pending approval");
						}
						if (!file.enabled) return t("settings.customModsDisabled", "Disabled");
						return (
							running()?.error ??
							(running()?.loaded
								? t("settings.customModsLoaded", "Loaded")
								: t("settings.customModsUnloaded", "Not loaded"))
						);
					};
					return (
						<ListRow
							name={file.name}
							description={status()}
							actions={
								<>
									<Show when={file.pendingApproval}>
										<Button
											data-non-setting="Review a custom mod approval"
											onClick={() => void customMods.review(file)}
										>
											{t("settings.customModsReviewButton", "Review")}
										</Button>
									</Show>
									<Switch
										data-non-setting="Enable or disable an individual custom mod"
										aria-label={file.name}
										checked={file.enabled}
										onChange={(e) => void customMods.setEnabled(file, e.currentTarget.checked)}
									/>
								</>
							}
						/>
					);
				}}
			</For>
		</SectionCard>
	);
}
