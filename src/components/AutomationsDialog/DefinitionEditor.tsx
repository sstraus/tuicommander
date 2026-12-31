import { createSignal, For, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import type { AutomationsStore } from "../../stores/automations";
import { repositoriesStore } from "../../stores/repositories";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import s from "./AutomationsDialog.module.css";
import type { AutomationTargetChoice, RepairTarget } from "./contract";
import { ScheduleFields } from "./ScheduleFields";
import { TemplatePicker } from "./TemplatePicker";

export function DefinitionEditor(props: { store: AutomationsStore; repairTarget?: RepairTarget }) {
	const store = props.store;
	const [targets, setTargets] = createSignal<AutomationTargetChoice[]>([]);
	const [targetError, setTargetError] = createSignal("");
	const [profiles, setProfiles] = createSignal<string[]>([]);
	const [profileError, setProfileError] = createSignal("");
	let editor: HTMLDivElement | undefined;
	onMount(() => {
		if (props.repairTarget) {
			const section = editor?.querySelector<HTMLElement>(`[data-automation-repair="${props.repairTarget}"]`);
			section?.scrollIntoView?.({ block: "center" });
			(section?.querySelector<HTMLElement>("input, select, textarea") ?? section)?.focus();
		}
		void store
			.targets()
			.then(setTargets)
			.catch((cause) => setTargetError(String(cause)));
		void store
			.profiles()
			.then(setProfiles)
			.catch((cause) => setProfileError(String(cause)));
	});
	const knownRepos = () => repositoriesStore.getOrderedRepos();
	return (
		<Show when={store.draft()}>
			{(draft) => (
				<div class={s.editor} ref={editor}>
					<fieldset class={s.group} disabled={store.busy()}>
						<legend>{t("automations.definition", "Definition")}</legend>
						<label>
							{t("automations.target", "Target")}
							<Select
								aria-label={t("automations.target", "Target")}
								value={(() => {
									const current = draft().target;
									if (!current || current.type === "agent") return "agent";
									return (
										targets().find(
											(choice) =>
												choice.target.type === current.type &&
												(choice.target.type === "bot" && current.type === "bot"
													? choice.target.id === current.id
													: choice.target.type === "workflow" &&
														current.type === "workflow" &&
														choice.target.publication.id === current.publication.id &&
														choice.target.publication.project === current.publication.project &&
														choice.target.publication.revision === current.publication.revision),
										)?.key ?? "unavailable"
									);
								})()}
								onChange={(event) => {
									const choice = targets().find((entry) => entry.key === event.currentTarget.value);
									if (!choice) return;
									store.setEditorError("inputs", "");
									store.setEditorError("subject", "");
									store.edit({
										target: choice.target,
										...(choice.repository ? { repository: choice.repository } : {}),
										...(choice.target.type === "agent"
											? {}
											: { workspace: { mode: "existing" }, close_on_finish: false }),
										...(choice.target.type === "workflow"
											? {
													prompt: "",
													precheck: draft().precheck ? { ...draft().precheck!, inject_output: false } : null,
												}
											: {}),
									});
								}}
							>
								<Show when={draft().target && draft().target?.type !== "agent"}>
									<option value="unavailable" disabled>
										{t("automations.savedTarget", "Saved target (not currently available)")}
									</option>
								</Show>
								<For each={targets()}>{(choice) => <option value={choice.key}>{choice.label}</option>}</For>
							</Select>
						</label>
						<Show when={targetError()}>
							<p role="alert">{targetError()}</p>
						</Show>
						<label>
							{t("automations.name", "Name")}
							<Input value={draft().name} onInput={(event) => store.edit({ name: event.currentTarget.value })} />
						</label>
						<div class={s.row}>
							<label>
								{t("automations.repository", "Repository")}
								<Select
									data-automation-repair="repository"
									aria-invalid={props.repairTarget === "repository"}
									value={draft().repository}
									onChange={(event) => store.edit({ repository: event.currentTarget.value })}
								>
									<option value="">{t("automations.chooseRepository", "Choose a repository")}</option>
									<Show when={draft().repository && !knownRepos().some((repo) => repo.path === draft().repository)}>
										<option
											data-automation-repair="repository"
											aria-invalid={props.repairTarget === "repository"}
											value={draft().repository}
										>
											{draft().repository}
										</option>
									</Show>
									<For each={knownRepos()}>{(repo) => <option value={repo.path}>{repo.displayName}</option>}</For>
								</Select>
							</label>
							<Show when={!draft().target || draft().target?.type === "agent"}>
								<label>
									{t("automations.runConfig", "Run config")}
									<Select
										data-automation-repair="run_config"
										aria-invalid={props.repairTarget === "run_config"}
										value={draft().run_config}
										onChange={(event) => store.edit({ run_config: event.currentTarget.value })}
									>
										<option value="">{t("automations.chooseProfile", "Choose a saved profile")}</option>
										<Show when={draft().run_config && !profiles().includes(draft().run_config)}>
											<option value={draft().run_config}>{draft().run_config}</option>
										</Show>
										<For each={profiles()}>{(name) => <option value={name}>{name}</option>}</For>
									</Select>
								</label>
							</Show>
						</div>
						<Show when={profileError()}>
							<p role="alert">{profileError()}</p>
						</Show>
						<p class={s.hint}>
							{t(
								"automations.permissions",
								"Uses this machine's configured agent permissions. Prompts are literal text.",
							)}
						</p>
						<Show when={draft().target?.type !== "workflow"}>
							<label>
								{t("automations.prompt", "Prompt")}
								<Textarea
									rows="5"
									value={draft().prompt}
									onInput={(event) => store.edit({ prompt: event.currentTarget.value })}
								/>
							</label>
						</Show>
						<Show when={draft().target?.type === "workflow"}>
							<label>
								{t("automations.workflowInputs", "Workflow inputs (JSON object)")}
								<Textarea
									rows="4"
									value={JSON.stringify(
										draft().target?.type === "workflow"
											? (draft().target as Extract<AutomationTargetChoice["target"], { type: "workflow" }>).inputs
											: {},
										null,
										2,
									)}
									onChange={(event) => {
										try {
											const value: unknown = JSON.parse(event.currentTarget.value);
											if (!value || Array.isArray(value) || typeof value !== "object")
												throw new Error(t("automations.objectRequired", "Enter a JSON object"));
											const target = draft().target;
											if (target?.type === "workflow")
												store.edit({ target: { ...target, inputs: value as Record<string, unknown> } });
											store.setEditorError("inputs", "");
										} catch (error) {
											store.setEditorError("inputs", String(error));
										}
									}}
								/>
							</label>
							<label>
								{t("automations.workflowSubject", "Workflow subject (JSON object or null)")}
								<Textarea
									rows="3"
									value={JSON.stringify(
										draft().target?.type === "workflow"
											? ((draft().target as Extract<AutomationTargetChoice["target"], { type: "workflow" }>).subject ??
													null)
											: null,
										null,
										2,
									)}
									onChange={(event) => {
										try {
											const value: unknown = JSON.parse(event.currentTarget.value);
											if (value !== null && (Array.isArray(value) || typeof value !== "object"))
												throw new Error(t("automations.subjectRequired", "Enter a JSON object or null"));
											const target = draft().target;
											if (target?.type === "workflow")
												store.edit({ target: { ...target, subject: value as Record<string, unknown> | null } });
											store.setEditorError("subject", "");
										} catch (error) {
											store.setEditorError("subject", String(error));
										}
									}}
								/>
							</label>
							<For each={["inputs", "subject"]}>
								{(field) => (
									<Show when={store.editorError(field)}>
										<p role="alert">{store.editorError(field)}</p>
									</Show>
								)}
							</For>
						</Show>
					</fieldset>
					<Show when={store.isNew() && (!draft().target || draft().target?.type === "agent")}>
						<TemplatePicker store={store} />
					</Show>
					<div data-automation-repair="schedule" tabIndex={-1}>
						<ScheduleFields store={store} />
					</div>
					<fieldset class={s.group} disabled={store.busy()}>
						<legend>{t("automations.workspace", "Workspace and limits")}</legend>
						<label>
							{t("automations.workspaceMode", "Workspace")}
							<Select
								value={draft().workspace.mode}
								onChange={(event) =>
									store.edit({
										workspace:
											event.currentTarget.value === "existing"
												? { mode: "existing" }
												: { mode: "new_per_run", base_branch: "" },
									})
								}
							>
								<option value="existing">{t("automations.existing", "Existing checkout")}</option>
								<option value="new_per_run" disabled={!!draft().target && draft().target?.type !== "agent"}>
									{t("automations.worktree", "New worktree per run")}
								</option>
							</Select>
						</label>
						<Show when={draft().workspace.mode === "new_per_run"}>
							<label>
								{t("automations.baseBranch", "Base branch")}
								<Input
									value={
										draft().workspace.mode === "new_per_run"
											? (draft().workspace as { base_branch: string }).base_branch
											: ""
									}
									onInput={(event) =>
										store.edit({ workspace: { mode: "new_per_run", base_branch: event.currentTarget.value } })
									}
								/>
							</label>
						</Show>
						<div class={s.row}>
							<label>
								{t("automations.maxDuration", "Maximum duration (seconds)")}
								<Input
									type="number"
									min="1"
									data-automation-repair="duration"
									aria-invalid={props.repairTarget === "duration"}
									value={draft().max_duration_secs}
									onInput={(event) => store.edit({ max_duration_secs: event.currentTarget.valueAsNumber })}
								/>
							</label>
							<label>
								{t("automations.grace", "Catch-up grace (seconds)")}
								<Input
									type="number"
									min="1"
									value={draft().grace_secs}
									onInput={(event) => store.edit({ grace_secs: event.currentTarget.valueAsNumber })}
								/>
							</label>
						</div>
						<label class={s.check}>
							<input
								type="checkbox"
								disabled={!!draft().target && draft().target?.type !== "agent"}
								checked={draft().close_on_finish ?? false}
								onChange={(event) => store.edit({ close_on_finish: event.currentTarget.checked })}
							/>
							{t("automations.closeOnFinish", "Close the run tab after confirmed completion")}
						</label>
						<p class={s.hint}>
							{t(
								"automations.closeOnFinishHint",
								"Off by default. Failed, unknown and input-blocked runs stay open. Worktrees and other tabs are not removed.",
							)}
						</p>
						<p class={s.hint}>
							{t(
								"automations.overlap",
								"Skip while a run is still open. Run now bypasses precheck, obeys capacity, and also works when paused.",
							)}
						</p>
					</fieldset>
					<fieldset class={s.group} disabled={store.busy()} data-automation-repair="precheck" tabIndex={-1}>
						<legend>{t("automations.precheck", "Precheck")}</legend>
						<label class={s.check}>
							<input
								type="checkbox"
								checked={draft().precheck !== null}
								onChange={(event) =>
									store.edit({
										precheck: event.currentTarget.checked
											? { command: "", timeout_secs: 30, inject_output: false }
											: null,
									})
								}
							/>
							{t("automations.enablePrecheck", "Run a shell precheck before scheduled runs")}
						</label>
						<Show when={draft().precheck}>
							{(precheck) => (
								<>
									<div class={s.row}>
										<label>
											{t("automations.precheckCommand", "Precheck command")}
											<Input
												value={precheck().command}
												onInput={(event) =>
													store.edit({ precheck: { ...precheck(), command: event.currentTarget.value } })
												}
											/>
										</label>
										<label>
											{t("automations.precheckTimeout", "Precheck timeout (seconds)")}
											<Input
												type="number"
												min="1"
												value={precheck().timeout_secs}
												onInput={(event) =>
													store.edit({ precheck: { ...precheck(), timeout_secs: event.currentTarget.valueAsNumber } })
												}
											/>
										</label>
									</div>
									<label class={s.check}>
										<input
											type="checkbox"
											disabled={draft().target?.type === "workflow"}
											checked={precheck().inject_output ?? false}
											onChange={(event) =>
												store.edit({ precheck: { ...precheck(), inject_output: event.currentTarget.checked } })
											}
										/>
										{t("automations.injectPrecheckOutput", "Include precheck stdout in the agent prompt")}
									</label>
									<p class={s.hint}>
										{t(
											"automations.precheckContextHint",
											"Off by default. Adds up to 16 KiB of escaped stdout as delimited data before your unchanged prompt. Truncation is marked; stderr is excluded. Run now bypasses precheck.",
										)}
									</p>
								</>
							)}
						</Show>
						<p class={s.hint}>
							{t(
								"automations.precheckHint",
								"Exit 0 runs the agent; other exits skip quietly. Precheck output is saved in history.",
							)}
						</p>
					</fieldset>
				</div>
			)}
		</Show>
	);
}
