import { type Component, createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { ACP_AGENTS, GROK_APPROVAL_NOTICE } from "../../agents";
import { useConfirmDialog } from "../../hooks/useConfirmDialog";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { mdTabsStore } from "../../stores/mdTabs";
import { registerModal } from "../../stores/modalStack";
import { settingsStore } from "../../stores/settings";
import { isTauri } from "../../transport";
import { HttpRpcError } from "../../transport/http";
import { openDialog } from "../../utils/nativeDialog";
import { ConfirmDialog } from "../ConfirmDialog";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import c from "./BotWorkspace.module.css";
import type { Bot, BotInput, PermissionMode } from "./types";

const PERMISSIONS: Record<PermissionMode, { label: () => string; hint: () => string }> = {
	ask: {
		label: () => t("bots.permissionAsk", "Ask"),
		hint: () => t("bots.permissionAskHint", "Asks before it changes a file or runs a command."),
	},
	edits: {
		label: () => t("bots.permissionEdits", "Auto-edit"),
		hint: () => t("bots.permissionEditsHint", "Changes files in the project. Asks before it does more."),
	},
	auto: {
		label: () => t("bots.permissionAuto", "Auto (reviewed)"),
		hint: () => t("bots.permissionAutoHint", "Works alone. Asks only when an action can be unsafe."),
	},
	full: {
		label: () => t("bots.permissionFull", "Full access"),
		hint: () => t("bots.permissionFullHint", "Changes files and runs commands without asking."),
	},
};
/** agy and Grok start with the permissions of their own settings. */
const hasPermissions = (harness: string) => ["ego", "codex", "claude"].includes(harness);

interface ContractDocument {
	text: string;
	defaultText: string;
	overridePath: string;
	isOverride: boolean;
	differsFromDefault: boolean;
	headings: { name: string; issue: "missing" | "empty" | null }[];
}

export const BotForm: Component<{
	bot?: Bot;
	initialType?: BotInput["botType"];
	onClose: () => void;
	onSaved?: (bot: Bot) => void;
	/** The backend holds a launch snapshot for this bot; falls back to the session binding. */
	launched?: boolean;
}> = (props) => {
	let modalRoot: HTMLFormElement | undefined;
	registerModal(
		() => {
			if (!saving()) props.onClose();
		},
		() => modalRoot,
	);
	const [name, setName] = createSignal(props.bot?.name ?? (props.initialType === "architect" ? "Architect" : ""));
	const [type, setType] = createSignal<BotInput["botType"]>(props.bot?.botType ?? props.initialType ?? "orchestrator");
	const [harness, setHarness] = createSignal(props.bot?.harness ?? "ego");
	const [command, setCommand] = createSignal(
		props.bot?.runConfig.command ?? (settingsStore.state.egoExecutable || "ego"),
	);
	// An older bot has no mode until its next start: the list is then empty, not a guess.
	const [permission, setPermission] = createSignal<PermissionMode | undefined>(
		props.bot ? (props.bot.permissionMode ?? undefined) : "edits",
	);
	const changeHarness = (next: string) => {
		setHarness(next);
		if (next !== props.bot?.harness && hasPermissions(next) && !permission()) setPermission("edits");
		const choice = ACP_AGENTS.find((agent) => agent.id === next);
		if (!choice) return;
		const binary = choice.binary;
		setCommand(next === "ego" ? settingsStore.state.egoExecutable || binary : binary);
		if (next === "ego") return;
		void invoke<{ path: string | null }>("detect_agent_binary", { binary })
			.then((detected) => {
				if (harness() === next && command() === binary && detected.path) setCommand(detected.path);
			})
			.catch((failure) => appLogger.warn("app", "Cannot locate the ACP adapter", failure));
	};
	const [executable, setExecutable] = createSignal<{ name: string; path: string | null }>();
	createEffect(() => {
		// The command `ego` means the ego executable from AI Chat settings.
		const name =
			harness() === "ego" && command() === "ego" ? settingsStore.state.egoExecutable.trim() || "ego" : command();
		setExecutable(undefined);
		if (!name.trim()) return;
		let active = true;
		const timer = setTimeout(() => {
			void invoke<Record<string, { path: string | null }>>("detect_all_agent_binaries", { binaries: [name] })
				.then((found) => {
					if (active) setExecutable({ name, path: found[name]?.path ?? null });
				})
				.catch((failure) => appLogger.warn("app", "Cannot check the ACP executable", failure));
		}, 180);
		onCleanup(() => {
			active = false;
			clearTimeout(timer);
		});
	});
	const [workingFolder, setWorkingFolder] = createSignal(props.bot?.workingFolder ?? "");
	const [notes, setNotes] = createSignal(props.bot?.notesFolder ?? "");
	// The suggestion fills only an empty new-bot field and follows the role while untouched.
	const [suggestion, setSuggestion] = createSignal("");
	const suggest = (botType: BotInput["botType"]) =>
		invoke<string>("suggest_bot_notes_folder", { botType })
			.then((folder) => {
				if (botType !== type()) return;
				const followSuggestion = notes() === suggestion();
				setSuggestion(folder);
				if (followSuggestion || !notes().trim()) setNotes(folder);
			})
			.catch((failure) => appLogger.warn("app", "Cannot suggest a bot notes folder", failure));
	onMount(() => {
		if (!props.bot) void suggest(type());
	});
	const dialogs = useConfirmDialog();
	const changeType = async (next: BotInput["botType"]) => {
		if (next === type()) return;
		if (
			contractChanged() &&
			!(await dialogs.confirm({
				title: t("bots.contractDiscardTitle", "Discard contract changes?"),
				message: t(
					"bots.contractDiscardMessage",
					"Changing Type replaces the unsaved contract with the selected role’s contract.",
				),
				okLabel: t("bots.contractDiscard", "Discard draft"),
				cancelLabel: t("common.cancel", "Cancel"),
				defaultButton: "cancel",
			}))
		)
			return;
		setType(next);
		if (!props.bot) void suggest(next);
	};
	const [existingBots, setExistingBots] = createSignal<Bot[] | undefined>(props.bot ? [] : undefined);
	const taken = (botType: BotInput["botType"]) => existingBots()?.find((bot) => bot.botType === botType);
	const typeUnavailable = () => !existingBots() || !!taken(type());
	const loadTypes = async () => {
		try {
			setExistingBots(await invoke<Bot[]>("list_bots"));
		} catch (failure) {
			setError(failureText(failure));
		}
	};
	onMount(() => {
		if (!props.bot) void loadTypes();
	});
	const started = () => props.launched ?? !!props.bot?.currentSessionBinding;
	const launchChanged = () =>
		!!props.bot &&
		(harness() !== props.bot.harness ||
			command() !== props.bot.runConfig.command ||
			workingFolder() !== props.bot.workingFolder ||
			notes() !== props.bot.notesFolder ||
			permission() !== (props.bot.permissionMode ?? undefined) ||
			contractChanged());
	const [pane, setPane] = createSignal<"settings" | "contract">("contract");
	const [contract, setContract] = createSignal<ContractDocument>();
	let contractEditor: HTMLTextAreaElement | undefined;
	const focusHeading = (name: string) => {
		const editor = contractEditor;
		if (!editor) return;
		const offset = editor.value.indexOf(`\n## ${name}\n`);
		if (offset < 0) return;
		editor.setSelectionRange(offset + 1, offset + 1);
		// Focusing the new selection lets the native editor reveal its caret,
		// including wrapped lines, without estimating text geometry.
		editor.focus();
	};
	const [baseline, setBaseline] = createSignal("");
	const [contractText, setContractText] = createSignal("");
	const [checked, setChecked] = createSignal(false);
	const [contractError, setContractError] = createSignal("");
	const contractChanged = () => contractText() !== baseline();
	const invalid = () => !checked() || !contract() || contract()!.headings.some((heading) => heading.issue);
	const failureText = (failure: unknown) => {
		if (failure instanceof HttpRpcError) return failure.detail;
		if (failure instanceof Error) return failure.message;
		return typeof failure === "object" && failure !== null && "error" in failure
			? String(failure.error)
			: String(failure);
	};
	createEffect(() => {
		const botType = type();
		let active = true;
		setContract(undefined);
		setChecked(false);
		setContractError("");
		void invoke<ContractDocument>("bot_contract", { request: { action: "read", botType } })
			.then((document) => {
				if (!active) return;
				setContract(document);
				setBaseline(document.text);
				setContractText(document.text);
				setChecked(true);
			})
			.catch((failure) => {
				if (active) setContractError(failureText(failure));
			});
		onCleanup(() => {
			active = false;
		});
	});
	createEffect(() => {
		const text = contractText();
		const botType = type();
		// Read owns the initial validation; only draft changes need another request.
		if (!contract()) return;
		if (text === contract()!.text) {
			setChecked(true);
			return;
		}
		setChecked(false);
		let active = true;
		const timer = setTimeout(() => {
			void invoke<ContractDocument>("bot_contract", { request: { action: "validate", botType, text } })
				.then((document) => {
					if (!active) return;
					setContract(document);
					setContractError("");
					setChecked(true);
				})
				.catch((failure) => {
					if (active) setContractError(failureText(failure));
				});
		}, 180);
		onCleanup(() => {
			active = false;
			clearTimeout(timer);
		});
	});
	const [paused, setPaused] = createSignal(props.bot?.triggersPaused ?? true);
	const [saving, setSaving] = createSignal(false);
	const [error, setError] = createSignal("");
	const browseWorkingFolder = async () => {
		try {
			const selected = await openDialog({
				title: t("bots.chooseWorkingFolder", "Choose working folder"),
				directory: true,
				multiple: false,
				defaultPath: workingFolder().trim() || undefined,
			});
			if (selected) setWorkingFolder(selected);
		} catch (failure) {
			setError(String(failure));
		}
	};
	const browseNotes = async () => {
		try {
			const selected = await openDialog({
				title: t("bots.chooseNotesFolder", "Choose notes folder"),
				directory: true,
				multiple: false,
				defaultPath: notes().trim() || undefined,
			});
			if (selected) setNotes(selected);
		} catch (failure) {
			setError(String(failure));
		}
	};
	const save = async (event: SubmitEvent) => {
		event.preventDefault();
		if (saving() || typeUnavailable() || invalid() || contractError()) return;
		setSaving(true);
		setError("");
		const input: BotInput = {
			name: name(),
			botType: type(),
			harness: harness(),
			runConfig: {
				...(props.bot?.runConfig ?? { name: name() }),
				command: command(),
				// Arguments and model identifiers belong to one program.
				...(props.bot?.harness === harness()
					? { args: props.bot.runConfig.args }
					: { args: harness() === "ego" ? ["acp"] : [], model: undefined }),
			},
			repositoryScope: type() === "architect" ? "all_registered_read" : "all_registered_read_write",
			workingFolder: workingFolder(),
			notesFolder: notes(),
			boundary: "",
			triggersPaused: paused(),
			contractVersion: props.bot?.contractVersion ?? "1",
			currentSessionBinding: props.bot?.currentSessionBinding ?? null,
			permissionMode: hasPermissions(harness()) ? permission() : props.bot?.permissionMode,
		};
		try {
			const bot = await invoke<Bot>("bot_contract", {
				request: { action: "save", id: props.bot?.id ?? null, input, text: contractText(), expectedText: baseline() },
			});
			mdTabsStore.addBot(bot.id, bot.name);
			props.onSaved?.(bot);
			props.onClose();
		} catch (failure) {
			if (typeof failure === "object" && failure !== null && "code" in failure && failure.code === "type_exists") {
				setError(t("bots.typeExists", "A bot of this type already exists. Open it or choose another type."));
				void loadTypes();
			} else setError(failureText(failure));
		} finally {
			setSaving(false);
		}
	};
	return (
		<div
			class={d.overlay}
			onClick={(event) => {
				if (event.target === event.currentTarget && !saving()) props.onClose();
			}}
		>
			<form
				class={`${d.popover} ${c.form}`}
				data-pane={pane()}
				aria-busy={saving()}
				ref={(form) => {
					modalRoot = form;
					const revealInvalid = () => setPane("settings");
					form.addEventListener("invalid", revealInvalid, true);
					onCleanup(() => form.removeEventListener("invalid", revealInvalid, true));
				}}
				role="dialog"
				aria-modal="true"
				aria-label={t("bots.formTitle", "Bot settings")}
				onSubmit={(event) => void save(event)}
				onClick={(event) => event.stopPropagation()}
			>
				<div class={d.header}>
					<h4>{t("bots.formTitle", "Bot settings")}</h4>
					<Button disabled={saving()} onClick={props.onClose}>
						{t("common.close", "Close")}
					</Button>
				</div>
				<div class={c.mobilePanes}>
					<SegmentedControl
						aria-label={t("bots.formPane", "Bot settings view")}
						value={pane()}
						onChange={setPane}
						options={[
							{ id: "settings", label: t("bots.settings", "Settings") },
							{ id: "contract", label: t("bots.contractTab", "Contract"), badge: invalid() && checked() ? 1 : 0 },
						]}
					/>
				</div>
				<div class={c.formBody}>
					<fieldset class={c.fields} disabled={saving()}>
						<label>
							{t("bots.name", "Name")}
							<Input required value={name()} onInput={(event) => setName(event.currentTarget.value)} />
						</label>
						<label>
							{t("bots.type", "Type")}
							<Select
								value={type()}
								disabled={!!props.bot || !existingBots()}
								onChange={(event) => {
									const next = event.currentTarget.value as BotInput["botType"];
									event.currentTarget.value = type();
									void changeType(next);
								}}
							>
								<For each={["orchestrator", "architect"] as const}>
									{(botType) => (
										<option value={botType} disabled={!!taken(botType)}>
											{botType === "orchestrator" ? "Orchestrator" : "Architect"}
											{taken(botType) ? ` · ${t("bots.typeTaken", "already exists")}` : ""}
										</option>
									)}
								</For>
							</Select>
						</label>
						<For each={existingBots() ?? []}>
							{(bot) => (
								<small>
									{t("bots.typeUsedBy", "{type} is already used by {name}.", {
										type: bot.botType === "orchestrator" ? "Orchestrator" : "Architect",
										name: bot.name,
									})}
								</small>
							)}
						</For>
						<label>
							{t("bots.harness", "Harness")}
							<Select
								aria-label={t("bots.harness", "Harness")}
								value={harness()}
								onChange={(event) => changeHarness(event.currentTarget.value)}
							>
								<For each={ACP_AGENTS}>{(agent) => <option value={agent.id}>{agent.name}</option>}</For>
								<Show when={!ACP_AGENTS.some((agent) => agent.id === harness())}>
									<option value={harness()} disabled>
										{t("bots.unsupportedHarness", "{harness} (not supported)", { harness: harness() })}
									</option>
								</Show>
							</Select>
							<Show when={harness() === "grok"}>
								<small>{t("acp.grokApprovalNotice", GROK_APPROVAL_NOTICE)}</small>
							</Show>
						</label>
						<label>
							{t("bots.command", "ACP executable")}
							<Input required value={command()} onInput={(event) => setCommand(event.currentTarget.value)} />
							<small>
								{t(
									"bots.commandHint",
									"Enter ego to use AI Chat settings, or the absolute path of the selected ACP adapter.",
								)}
							</small>
						</label>
						<Show when={executable()}>
							{(check) => (
								<p class={c.executable} data-missing={!check().path} role="status">
									{check().path
										? t("bots.executableFound", "Found: {path}", { path: check().path ?? "" })
										: t(
												"bots.executableMissing",
												"{command} was not found. Install it or enter its absolute path. You can save this bot now, but it cannot run until its executable is found.",
												{ command: check().name },
											)}
								</p>
							)}
						</Show>
						<Show when={hasPermissions(harness())}>
							<label>
								{t("bots.permissions", "Permissions")}
								<Select
									aria-label={t("bots.permissions", "Permissions")}
									value={permission() ?? ""}
									onChange={(event) => setPermission(event.currentTarget.value as PermissionMode)}
								>
									<Show when={!permission()}>
										<option value="" disabled />
									</Show>
									<For each={Object.keys(PERMISSIONS) as PermissionMode[]}>
										{(mode) => <option value={mode}>{PERMISSIONS[mode].label()}</option>}
									</For>
								</Select>
								<Show when={permission()}>{(mode) => <small>{PERMISSIONS[mode()].hint()}</small>}</Show>
							</label>
							<Show
								when={
									props.bot?.permissionKept &&
									harness() === props.bot.harness &&
									permission() === props.bot.permissionMode
								}
							>
								<small>
									{t("bots.permissionKept", "Kept from before. The {harness} settings no longer change this bot.", {
										harness: ACP_AGENTS.find((agent) => agent.id === harness())?.name.split(" (")[0] ?? harness(),
									})}
								</small>
							</Show>
						</Show>
						<label>
							{t("bots.repos", "Repositories")}
							<output>
								{type() === "architect"
									? t("bots.readRepos", "All registered repositories · read")
									: t("bots.writeRepos", "All registered repositories · read and write")}
							</output>
						</label>
						<label>
							{t("bots.workingFolder", "Working folder")}
							<div class={c.pathRow}>
								<Input
									required={!!props.bot}
									aria-label={t("bots.workingFolder", "Working folder")}
									value={workingFolder()}
									onInput={(event) => setWorkingFolder(event.currentTarget.value)}
								/>
								<Show when={isTauri()}>
									<Button type="button" onClick={() => void browseWorkingFolder()}>
										{t("bots.browseNotesFolder", "Browse…")}
									</Button>
								</Show>
							</div>
							<small>
								{t(
									"bots.workingFolderHelp",
									"The bot starts here. Default: a folder of its own. Changes apply at the next bot process start.",
								)}
							</small>
						</label>
						<label>
							{t("bots.notesFolder", "Notes folder")}
							<div class={c.pathRow}>
								<Input
									required
									aria-label={t("bots.notesFolder", "Notes folder")}
									value={notes()}
									onInput={(event) => setNotes(event.currentTarget.value)}
								/>
								<Show when={isTauri()}>
									<Button type="button" onClick={() => void browseNotes()}>
										{t("bots.browseNotesFolder", "Browse…")}
									</Button>
								</Show>
							</div>
							<Show when={!props.bot && suggestion() && notes() === suggestion()}>
								<small>
									{t("bots.suggestedNotes", "Suggested folder on the host. Change it if you keep notes elsewhere.")}
								</small>
							</Show>
						</label>
						<label>
							{t("bots.triggers", "Triggers")}
							<Select
								value={paused() ? "paused" : "enabled"}
								onChange={(event) => setPaused(event.currentTarget.value === "paused")}
							>
								<option value="paused">{t("bots.pause", "Pause triggers")}</option>
								<option value="enabled">{t("bots.resume", "Resume triggers")}</option>
							</Select>
						</label>
						<p>
							{t(
								"bots.triggersHint",
								"Configure individual triggers in Automations. The role and its contract are instructions, not tool restrictions.",
							)}
						</p>
						<Show when={started() && launchChanged()}>
							<p role="status">
								{harness() !== props.bot?.harness
									? paused()
										? t(
												"bots.programPendingPaused",
												"When you resume the bot, it starts a new session with the new program.",
											)
										: t(
												"bots.programPending",
												"When the current turn ends, the bot starts a new session with the new program.",
											)
									: t(
											"bots.savedNotActive",
											"This bot has started. Its running process keeps the executable, working folder, notes folder and contract it started with. Changes apply at the next bot process start, including after a TUIC restart. The conversation resumes.",
										)}
							</p>
						</Show>
					</fieldset>
					<section class={c.contractPanel} aria-label={t("bots.contractTitle", "Engagement contract")}>
						<div class={c.contractHeader}>
							<h3>
								{t("bots.contractTitle", "Engagement contract")} · {type()}
							</h3>
							<p>
								{t(
									"bots.contractShared",
									"Shared by every bot of this role on this machine. Running processes and their session rotations keep their text. The next bot process start uses the current contract and resumes the conversation.",
								)}
							</p>
							<Button
								disabled={saving() || !contract() || contractText() === contract()!.defaultText}
								onClick={() => {
									setChecked(false);
									setContractText(contract()!.defaultText);
								}}
							>
								{t("bots.contractReset", "Reset to default")}
							</Button>
						</div>
						<Show when={contract()} fallback={<p role="status">{t("common.loading", "Loading…")}</p>}>
							{(document) => (
								<>
									<p class={c.contractSource}>
										{document().isOverride
											? t("bots.contractOverride", "Effective text: machine override")
											: t("bots.contractDefault", "Effective text: shipped default")}
										{" · "}
										<code>{document().overridePath}</code>
									</p>
									<div class={c.contractEditor}>
										<nav class={c.contractOutline} aria-label={t("bots.contractHeadings", "Required headings")}>
											<strong>{t("bots.contractHeadings", "Required headings")}</strong>
											<For each={document().headings}>
												{(heading) => (
													<p data-invalid={!!heading.issue}>
														<Show
															when={heading.issue !== "missing"}
															fallback={
																<>
																	{heading.name} · {t("bots.contractMissing", "missing")}
																</>
															}
														>
															<button
																type="button"
																data-control-layout="row"
																class={c.contractHeading}
																onClick={() => focusHeading(heading.name)}
															>
																<Show when={!heading.issue}>
																	<svg
																		width="12"
																		height="12"
																		viewBox="0 0 16 16"
																		fill="currentColor"
																		aria-label={t("common.valid", "Valid")}
																		role="img"
																	>
																		<path d="m6 11.2-3.1-3.1 1.2-1.2L6 8.8l5.9-5.9 1.2 1.2z" />
																	</svg>
																</Show>
																<span>
																	{heading.name}
																	<Show when={heading.issue === "empty"}> · {t("bots.contractEmpty", "empty")}</Show>
																</span>
															</button>
														</Show>
													</p>
												)}
											</For>
										</nav>
										<Textarea
											ref={contractEditor}
											class={c.contractText}
											spellcheck={false}
											aria-label={t("bots.contractMarkdown", "Engagement contract Markdown")}
											aria-invalid={checked() && invalid()}
											disabled={saving()}
											value={contractText()}
											onInput={(event) => {
												setChecked(false);
												setContractText(event.currentTarget.value);
											}}
										/>
									</div>
									<Show when={checked() && invalid()}>
										<div class={c.contractFailure} role="alert">
											<p>
												{t(
													"bots.contractInvalid",
													"Each required level-two heading needs a non-empty body. Fix the marked headings before saving.",
												)}
											</p>
											<For each={document().headings}>
												{(heading) => (
													<Show when={heading.issue}>
														<p>
															<code>## {heading.name}</code>
															{" · "}
															{heading.issue === "missing"
																? t("bots.contractMissing", "missing")
																: t("bots.contractEmpty", "empty")}
														</p>
													</Show>
												)}
											</For>
										</div>
									</Show>
									<p class={c.contractStatus} role="status">
										{document().differsFromDefault
											? t(
													"bots.contractDiffers",
													"Differs from the shipped default. An override replaces the whole contract and does not receive later shipped changes until you reset it to default.",
												)
											: t("bots.contractMatches", "Matches the shipped default. Saving removes any machine override.")}
									</p>
								</>
							)}
						</Show>
					</section>
				</div>
				<Show when={contractError() || error()}>
					<p class={c.contractFailure} role="alert">
						{contractError() || error()}
					</p>
				</Show>
				<div class={d.actions}>
					<Button
						type="submit"
						variant="primary"
						disabled={saving() || typeUnavailable() || invalid() || !!contractError()}
					>
						{props.bot ? t("common.save", "Save") : t("bots.createOpen", "Create and open")}
					</Button>
				</div>
			</form>
			<ConfirmDialog
				visible={dialogs.dialogState() !== null}
				title={dialogs.dialogState()?.title ?? ""}
				message={dialogs.dialogState()?.message ?? ""}
				confirmLabel={dialogs.dialogState()?.confirmLabel}
				cancelLabel={dialogs.dialogState()?.cancelLabel}
				defaultButton={dialogs.dialogState()?.defaultButton}
				onClose={dialogs.handleClose}
				onConfirm={dialogs.handleConfirm}
			/>
		</div>
	);
};
