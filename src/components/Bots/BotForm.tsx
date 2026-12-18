import { type Component, createSignal, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { mdTabsStore } from "../../stores/mdTabs";
import { registerModal } from "../../stores/modalStack";
import { settingsStore } from "../../stores/settings";
import { isTauri } from "../../transport";
import { openDialog } from "../../utils/nativeDialog";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import c from "./BotWorkspace.module.css";
import type { Bot, BotInput } from "./types";

export const BotForm: Component<{
	bot?: Bot;
	initialType?: BotInput["botType"];
	onClose: () => void;
	onSaved?: (bot: Bot) => void;
	/** The backend holds a launch snapshot for this bot; falls back to the session binding. */
	launched?: boolean;
}> = (props) => {
	registerModal(props.onClose);
	const [name, setName] = createSignal(props.bot?.name ?? (props.initialType === "architect" ? "Architect" : ""));
	const [type, setType] = createSignal<BotInput["botType"]>(props.bot?.botType ?? props.initialType ?? "orchestrator");
	const [harness, setHarness] = createSignal(props.bot?.harness ?? "ego");
	const [command, setCommand] = createSignal(
		props.bot?.runConfig.command ?? (settingsStore.state.egoExecutable || "ego"),
	);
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
	const changeType = (next: BotInput["botType"]) => {
		setType(next);
		if (!props.bot) void suggest(next);
	};
	const started = () => props.launched ?? !!props.bot?.currentSessionBinding;
	const launchChanged = () =>
		!!props.bot &&
		(command() !== props.bot.runConfig.command ||
			notes() !== props.bot.notesFolder ||
			boundary() !== props.bot.boundary);
	const [boundary, setBoundary] = createSignal(props.bot?.boundary ?? "");
	const [paused, setPaused] = createSignal(props.bot?.triggersPaused ?? true);
	const [saving, setSaving] = createSignal(false);
	const [error, setError] = createSignal("");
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
		setSaving(true);
		setError("");
		const input: BotInput = {
			name: name(),
			botType: type(),
			harness: harness(),
			runConfig: props.bot
				? { ...props.bot.runConfig, command: command() }
				: { name: name(), command: command(), args: ["acp"] },
			repositoryScope: type() === "architect" ? "all_registered_read" : "all_registered_read_write",
			notesFolder: notes(),
			boundary: boundary(),
			triggersPaused: paused(),
			contractVersion: props.bot?.contractVersion ?? "1",
			currentSessionBinding: props.bot?.currentSessionBinding ?? null,
		};
		try {
			const bot = await invoke<Bot>(props.bot ? "update_bot" : "create_bot", { id: props.bot?.id, input });
			mdTabsStore.addBot(bot.id, bot.name);
			props.onSaved?.(bot);
			props.onClose();
		} catch (failure) {
			setError(
				typeof failure === "object" && failure !== null && "error" in failure ? String(failure.error) : String(failure),
			);
		} finally {
			setSaving(false);
		}
	};
	return (
		<div class={d.overlay} onClick={props.onClose}>
			<form
				class={`${d.popover} ${c.form}`}
				role="dialog"
				aria-modal="true"
				aria-label={t("bots.formTitle", "Bot settings")}
				onSubmit={(event) => void save(event)}
				onClick={(event) => event.stopPropagation()}
			>
				<div class={d.header}>
					<h4>{t("bots.formTitle", "Bot settings")}</h4>
					<Button onClick={props.onClose}>{t("common.close", "Close")}</Button>
				</div>
				<div class={c.fields}>
					<label>
						{t("bots.name", "Name")}
						<Input required value={name()} onInput={(event) => setName(event.currentTarget.value)} />
					</label>
					<label>
						{t("bots.type", "Type")}
						<Select
							value={type()}
							disabled={!!props.bot}
							onChange={(event) => changeType(event.currentTarget.value as BotInput["botType"])}
						>
							<option value="orchestrator">Orchestrator</option>
							<option value="architect">Architect</option>
						</Select>
					</label>
					<label>
						{t("bots.harness", "Harness")}
						<Select value={harness()} onChange={(event) => setHarness(event.currentTarget.value)}>
							<option value="ego">ego</option>
							<Show when={harness() !== "ego"}>
								<option value={harness()} disabled>
									{t("bots.unsupportedHarness", "{harness} (not supported)", { harness: harness() })}
								</option>
							</Show>
						</Select>
					</label>
					<label>
						{t("bots.command", "ACP executable")}
						<Input required value={command()} onInput={(event) => setCommand(event.currentTarget.value)} />
						<small>
							{t("bots.commandHint", "Enter ego to use the ego executable from AI Chat settings, or an absolute path.")}
						</small>
					</label>
					<label>
						{t("bots.repos", "Repositories")}
						<output>
							{type() === "architect"
								? t("bots.readRepos", "All registered repositories · read")
								: t("bots.writeRepos", "All registered repositories · read and write")}
						</output>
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
						{t("bots.boundary", "Boundary in words")}
						<Textarea value={boundary()} onInput={(event) => setBoundary(event.currentTarget.value)} />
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
							"Configure individual triggers in Automations. Role and boundary are instructions, not tool restrictions.",
						)}
					</p>
					<Show when={started() && launchChanged()}>
						<p role="status">
							{t(
								"bots.savedNotActive",
								"This bot has started. Its running session keeps the executable, notes folder and boundary it started with. Saving records the change but does not apply it to the running bot.",
							)}
						</p>
					</Show>
					<Show when={error()}>
						<p role="alert">{error()}</p>
					</Show>
				</div>
				<div class={d.actions}>
					<Button type="submit" variant="primary" disabled={saving()}>
						{props.bot ? t("common.save", "Save") : t("bots.createOpen", "Create and open")}
					</Button>
				</div>
			</form>
		</div>
	);
};
