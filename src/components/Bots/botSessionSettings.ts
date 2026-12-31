import { type Accessor, createMemo, createResource, createSignal } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import type { AcpAttachmentSnapshot, AcpSessionConfigOption, AcpSessionConfigOptionValue } from "../../types/acp";
import {
	AUTO_MODEL,
	optionValueName,
	SESSION_SETTINGS_UNAVAILABLE,
	type SelectOption,
	type SessionSettings,
} from "../AIChatPanel/SessionControls";

interface ModelSettings {
	autoOffered: boolean;
	auto: boolean;
	isDefault: boolean;
	pick: { model: string; left: number; window: "five_hour" | "weekly" | "monthly" | "other" } | null;
}

/** The program adds the route to a name, as in "GPT-6.2 Sol  (openai-codex)". */
function shortName(option: SelectOption, value: string): string {
	const name = optionValueName(option, value);
	const route = value.split("/")[0];
	return (name.endsWith(`(${route})`) ? name.slice(0, -route.length - 2).trim() : name).split("/").at(-1) ?? name;
}

function creditLeft(pick: NonNullable<ModelSettings["pick"]>): string {
	const left = String(Math.round(pick.left));
	if (pick.window === "weekly") return t("bots.creditWeek", "{left}% left this week", { left });
	if (pick.window === "monthly") return t("bots.creditMonth", "{left}% left this month", { left });
	if (pick.window === "five_hour") return t("bots.creditFiveHours", "{left}% left in the 5-hour window", { left });
	return t("bots.credit", "{left}% left", { left });
}

/** Model and effort of the open bot session, for the session settings window of AI Chat. */
export function createBotSessionSettings(options: {
	selected: Accessor<string>;
	session: Accessor<{ sessionId: string; attachment: AcpAttachmentSnapshot } | undefined>;
	busy: Accessor<boolean>;
	reload: () => Promise<unknown>;
	failureText: (failure: unknown) => string;
}) {
	const [error, setError] = createSignal<string | null>(null);
	const [pending, setPending] = createSignal(false);
	// Each poll brings new objects. Equal options must not redraw a list that is open.
	const configOptions = createMemo<AcpSessionConfigOption[]>(
		() =>
			(options.session()?.attachment.configOptions ?? []).filter(
				(option) => option.type === "select" && (option.category === "model" || option.category === "thought_level"),
			),
		[],
		{ equals: (before, after) => JSON.stringify(before) === JSON.stringify(after) },
	);
	const option = (category: string) =>
		configOptions().find((option): option is SelectOption => option.type === "select" && option.category === category);
	const model = () => option("model");
	const [view, { mutate, refetch }] = createResource(
		() => {
			const current = model()?.currentValue;
			return current ? JSON.stringify([options.selected(), options.session()?.sessionId, current]) : false;
		},
		async (): Promise<{ id: string; value: ModelSettings } | undefined> => {
			const id = options.selected();
			try {
				return { id, value: await invoke<ModelSettings>("bot_model_settings", { input: { action: "get", id } }) };
			} catch (failure) {
				appLogger.warn("app", "Cannot read the model settings of the bot", failure);
				return undefined;
			}
		},
	);
	// A value that loads must not suspend the conversation, and a bot must not show that of another.
	const settings = () => {
		const latest = model() && (view.state === "ready" || view.state === "refreshing") ? view.latest : undefined;
		return latest?.id === options.selected() ? latest.value : undefined;
	};
	const run = async (input: { action: string; model?: string; effort?: string; on?: boolean }) => {
		const id = options.selected();
		setPending(true);
		setError(null);
		try {
			const value = await invoke<ModelSettings>("bot_model_settings", { input: { ...input, id } });
			await options.reload();
			mutate({ id, value });
		} catch (failure) {
			setError(options.failureText(failure));
		} finally {
			setPending(false);
		}
	};
	const autoNote = () => {
		const offered = model();
		if (!offered) return "";
		const now = shortName(offered, offered.currentValue);
		const pick = settings()?.pick;
		if (!pick)
			return t(
				"bots.autoUnknown",
				"Now {model}: the credit of the accounts is not known, so the bot keeps this model.",
				{ model: now },
			);
		if (pick.model === offered.currentValue)
			return t("bots.autoNow", "Now {model}: its account has the most credit, {credit}.", {
				model: now,
				credit: creditLeft(pick),
			});
		return t(
			"bots.autoNext",
			"Now {model}. The next new session uses {next}: its account has the most credit, {credit}.",
			{ model: now, next: shortName(offered, pick.model), credit: creditLeft(pick) },
		);
	};
	const chat: SessionSettings = {
		configOptions,
		busy: () => options.busy() || pending(),
		error,
		clearError: () => setError(null),
		setOption: (configId: string, value: AcpSessionConfigOptionValue) => {
			const choice = String(value.value);
			if (configId !== model()?.configId) return run({ action: "setEffort", effort: choice });
			return run(choice === AUTO_MODEL ? { action: "setAuto" } : { action: "setModel", model: choice });
		},
		stored: {
			autoOffered: () => !!settings()?.autoOffered,
			auto: () => !!settings()?.auto,
			autoNote,
			isDefault: () => !!settings()?.isDefault,
			disabled: () => pending() || !settings(),
			setDefault: (on) => run({ action: "setDefault", on }),
		},
	};
	return {
		chat,
		/** The credit changes without a change of the session. */
		refresh: () => void refetch(),
		model: () => model()?.currentValue,
		port: {
			summary: () => {
				const names = [model(), option("thought_level")].flatMap((option) =>
					option ? [shortName(option, option.currentValue)] : [],
				);
				if (!names.length) return t("bots.modelPending", "Model: pending");
				const text = names.join(" · ");
				return settings()?.auto ? t("bots.autoSummary", "Auto: {choice}", { choice: text }) : text;
			},
			label: t("bots.changeModel", "Change model and reasoning"),
			enabled: () => configOptions().length > 0,
			unavailable: () => options.session()?.attachment.configFailure ?? SESSION_SETTINGS_UNAVAILABLE,
		},
	};
}
