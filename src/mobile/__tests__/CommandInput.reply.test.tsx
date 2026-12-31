import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../../__tests__/mocks/tauri";
import { toastsStore } from "../../stores/toasts";
import { CommandInput } from "../components/CommandInput";
import { TerminalKeybar } from "../components/TerminalKeybar";
import { phonePresentation } from "../utils/deriveStatus";

let dispose: (() => void) | undefined;
beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] }));
afterEach(async () => {
	dispose?.();
	document.body.replaceChildren();
	await vi.runOnlyPendingTimersAsync();
	vi.useRealTimers();
});

// Catches: the phone refuses free text locally when a declared question is busy.
it.each([
	{ agentType: "claude", workingDeclared: false },
	{ agentType: "codex", workingDeclared: false },
	{ agentType: "ego", workingDeclared: false },
	{ agentType: "claude", workingDeclared: true },
])(
	"submits a busy $agentType declared-question draft with working presentation=$workingDeclared through the checked host reply route",
	async ({ agentType, workingDeclared }) => {
		const presentation = phonePresentation({
			activity: "question",
			shell_state: "busy",
			awaiting_input: true,
			question_is_declared: workingDeclared,
			rate_limited: false,
			last_activity_ms: 0,
		});
		const wire: unknown[] = [];
		const queued: string[] = [];
		registerTauriCommand("submit_agent_reply", (args) => {
			if (args?.composerAction === "snapshot")
				return { accepted: true, composer: { revision: 0, known: true, text: "" } };
			wire.push({ sessionId: args?.sessionId, input: args?.input, composerAction: args?.composerAction });
			return { status: "queued", submitted: true, accepted: true, typed: false, acknowledged: false, queued: 1 };
		});
		const host = document.createElement("div");
		document.body.append(host);
		let submit: (() => boolean) | undefined;
		let insert: ((text: string) => void) | undefined;
		dispose = render(
			() =>
				createComponent(CommandInput, {
					sessionId: "busy-declared",
					agentType,
					managedSession: true,
					stateKnown: true,
					sessionExists: true,
					busy: true,
					awaitingInput: presentation.awaitingInput,
					replyToQuestion: presentation.needsYou,
					onQueued: (sessionId) => queued.push(sessionId),
					onRegisterInsertText: (fn) => {
						insert = fn;
					},
					onRegisterSubmit: (fn) => {
						submit = fn;
					},
				}),
			host,
		);
		await vi.advanceTimersByTimeAsync(0);
		insert?.("blue");
		expect(host.querySelector(".cm-content")?.textContent).toBe("blue");
		expect(submit?.()).toBe(true);
		await vi.advanceTimersByTimeAsync(0);
		expect(wire).toEqual([{ sessionId: "busy-declared", input: "blue", composerAction: "reply" }]);
		expect(queued).toEqual(["busy-declared"]);
		if (!workingDeclared)
			expect(toastsStore.toasts.map(({ title, message, level }) => ({ title, message, level }))).toEqual([
				{ title: "Prompt queued", message: "Waiting for the next ready window", level: "info" },
			]);
		await vi.advanceTimersByTimeAsync(50);
		expect(host.querySelector(".cm-placeholder")?.textContent).toBe("Type a command...");
	},
);

// The host snapshot test asserts takes_text=true for plain declared questions and
// false only for explicit yes_no. Native dialog controls keep their existing path.
it.each([
	{ takesText: true, answers: [] },
	{ takesText: false, answers: ["Yes", "No"] },
])("renders the host answer capability $takesText without guessing from awaiting", ({ takesText, answers }) => {
	const host = document.createElement("div");
	document.body.append(host);
	dispose = render(
		() =>
			createComponent(TerminalKeybar, {
				sessionId: "declared-text",
				agentType: "claude",
				awaitingInput: true,
				takesText,
			}),
		host,
	);
	expect(
		[...host.querySelectorAll("button")]
			.map((button) => button.textContent?.trim())
			.filter((text) => text === "Yes" || text === "No"),
	).toEqual(answers);
});
