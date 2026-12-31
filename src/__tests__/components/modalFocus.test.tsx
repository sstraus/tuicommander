// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { type JSX, Show } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockInvoke, registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

// The designer loads a graph editor; only the actions that it receives matter here.
vi.mock("../../components/WorkflowDesigner/NeutralDesigner", () => ({
	NeutralDesigner: (props: { actions: JSX.Element }) => <header>{props.actions}</header>,
}));

import { listen } from "@tauri-apps/api/event";
import { NewConversationDialog } from "../../components/AIChatPanel/NewConversationDialog";
import { AutofixDialog } from "../../components/AutofixDialog/AutofixDialog";
import { PageDialog } from "../../components/BrowserTab/BrowserOverlays";
import { ChangelogModal } from "../../components/ChangelogModal/ChangelogModal";
import { ConfirmDialog } from "../../components/ConfirmDialog/ConfirmDialog";
import { ErrorLogPanel } from "../../components/ErrorLogPanel/ErrorLogPanel";
import { GeneratorsModal } from "../../components/GeneratorsModal/GeneratorsModal";
import { HelpPanel } from "../../components/HelpPanel/HelpPanel";
import { McpConfirmHost } from "../../components/McpConfirmHost/McpConfirmHost";
import { McpPopup } from "../../components/McpPopup/McpPopup";
import { ProcessManagerModal } from "../../components/ProcessManagerModal/ProcessManagerModal";
import { PromptDrawer } from "../../components/PromptDrawer/PromptDrawer";
import { CloseDialog } from "../../components/QuitDialog/CloseDialog";
import { RemoteQrDialog } from "../../components/RemoteQrDialog/RemoteQrDialog";
import { SettingsShell } from "../../components/SettingsPanel/SettingsShell";
import { ColorPickerDialog } from "../../components/shared/ColorPickerDialog";
import { ComposeControl } from "../../components/shared/ComposeControl";
import CanvasTerminal from "../../components/Terminal/CanvasTerminal";
import { TunnelsPanel } from "../../components/TunnelsPanel/TunnelsPanel";
import { WhatsNewDialog } from "../../components/WhatsNewDialog/WhatsNewDialog";
import { WorkflowsDialog } from "../../components/WorkflowsDialog/WorkflowsDialog";
import { WorktreeManager } from "../../components/WorktreeManager/WorktreeManager";
import { useKeyboardRedirect } from "../../hooks/useKeyboardRedirect";
import { closeDialogStore } from "../../stores/closeDialog";
import { errorLogStore } from "../../stores/errorLog";
import { __resetMcpConfirmQueue } from "../../stores/mcpConfirm";
import { mcpPopupStore } from "../../stores/mcpPopup";
import { registerModal } from "../../stores/modalStack";
import { createPromptDraft } from "../../stores/promptDraft";
import { promptLibraryStore } from "../../stores/promptLibrary";
import { storiesUi } from "../../stores/storiesUi";
import { terminalsStore } from "../../stores/terminals";
import { tunnelPanelStore } from "../../stores/tunnelPanel";
import { workflowsUi } from "../../stores/workflowsUi";
import { worktreeManagerStore } from "../../stores/worktreeManager";
import { focusedTerminal, press } from "../helpers/focusedTerminal";

const none = () => {};
const handlers: Record<string, (raw: unknown) => void> = {};
let terminal: ReturnType<typeof focusedTerminal>;

function open(dialog: () => JSX.Element, present: () => void = none) {
	press("l");
	const view = render(() => {
		useKeyboardRedirect();
		return dialog();
	});
	present();
	return view;
}

beforeEach(() => {
	terminal = focusedTerminal();
	registerVoidTauriCommands("mcp_confirm_response");
	vi.mocked(listen).mockImplementation(async (type, handler) => {
		handlers[type] = (payload) => handler({ event: type, id: 0, payload } as never);
		return none;
	});
});
afterEach(() => {
	cleanup();
	__resetMcpConfirmQueue();
	terminal.remove();
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
	Reflect.deleteProperty(document, "fonts");
});

const ask = (id: string) =>
	handlers["mcp-confirm"]?.({ request_id: id, title: `Delete ${id}?`, message: "The agent asks." });

// Catches: the terminal keeps the focus behind the dialog, so the typed line runs in the shell.
describe("a dialog over a focused terminal", () => {
	const store = (opener: { open: () => void }) => () => opener.open();
	it.each<[string, () => JSX.Element, (() => void)?]>([
		["Close", () => <CloseDialog />, () => closeDialogStore.present({ kind: "ask", sessions: 2 })],
		["Changelog", () => <ChangelogModal repoPath="/repo" onClose={none} />],
		["What's new", () => <WhatsNewDialog visible version="1" highlights={[]} contributions={[]} onClose={none} />],
		["Help", () => <HelpPanel visible onClose={none} />],
		["Generators", () => <GeneratorsModal onClose={none} />],
		["Color picker", () => <ColorPickerDialog visible title="Color" currentColor="" onClose={none} onConfirm={none} />],
		["Processes", () => <ProcessManagerModal onClose={none} />],
		["Auto-fix", () => <AutofixDialog repoPath="/repo" issueNumber={1} onConfirm={none} onClose={none} />],
		["Remote QR", () => <RemoteQrDialog onClose={none} />],
		["New conversation", () => <NewConversationDialog chat={{ error: () => null } as never} onClose={none} />],
		[
			"Settings",
			() => (
				<SettingsShell visible title="Settings" tabs={[]} activeTab="" onTabChange={none} onClose={none} children="" />
			),
		],
		["Tunnels", () => <TunnelsPanel />, store(tunnelPanelStore)],
		["MCP servers", () => <McpPopup onOpenSettings={none} />, store(mcpPopupStore)],
		["Worktrees", () => <WorktreeManager />, store(worktreeManagerStore)],
		["Error log", () => <ErrorLogPanel />, store(errorLogStore)],
		["Prompt library", () => <PromptDrawer />, () => promptLibraryStore.openDrawer()],
	])("%s keeps typed keys and returns the focus", (_name, dialog, present) => {
		const { unmount } = open(dialog, present);
		press("x", "Tab", "y", "Enter");
		expect(terminal.pty).toBe("l");
		unmount();
		expect(document.activeElement).toBe(terminal.input);
	});

	it("Confirm keeps typed keys, confirms on Enter and returns the focus", () => {
		const outcome: string[] = [];
		const { unmount } = open(() => (
			<ConfirmDialog
				visible
				title="Close terminal?"
				message=""
				onClose={() => outcome.push("close")}
				onConfirm={() => outcome.push("confirm")}
			/>
		));
		press("x", " ");
		expect(outcome).toEqual([]);
		press("Enter");
		expect(outcome).toEqual(["confirm"]);
		expect(terminal.pty).toBe("l");
		unmount();
		expect(document.activeElement).toBe(terminal.input);
	});

	// Catches also: the next request inherits the focused Confirm button and Enter approves it.
	it("MCP confirmation is not answered by keys typed while it opens", async () => {
		open(() => <McpConfirmHost />);
		await waitFor(() => expect(handlers["mcp-confirm"]).toBeTypeOf("function"));
		ask("one");
		ask("two");
		await screen.findByText("Delete one?");
		press("y", " ", "Enter");
		expect(terminal.pty).toBe("l");
		expect(screen.getByText("Delete one?")).toBeTruthy();

		screen.getByRole("button", { name: "Confirm" }).focus();
		press("Enter", "Enter");
		expect(screen.getByText("Delete two?")).toBeTruthy();
	});
});

describe("focus around a dialog", () => {
	const Dialog = (props: { label: string }) => {
		let root: HTMLDivElement | undefined;
		registerModal(none, () => root);
		return (
			<div ref={root} role="dialog" aria-label={props.label}>
				<button type="button">Close</button>
			</div>
		);
	};

	// Catches: the insertion point stays in the terminal behind the dialog. An input method, dictation or
	// a text expander sends no key, and the browser inserts at that point, not at the focused element.
	it("takes the insertion point from the field behind it, not a selection of page text", () => {
		const selection = document.getSelection()!;
		// jsdom moves the selection with the focus. Chrome keeps it when the new element is not editable,
		// and reports the parent of an input as its place.
		const focus = HTMLElement.prototype.focus;
		vi.spyOn(HTMLElement.prototype, "focus").mockImplementation(function (this: HTMLElement, options) {
			const kept = selection.rangeCount ? selection.getRangeAt(0).cloneRange() : undefined;
			focus.call(this, options);
			selection.removeAllRanges();
			if (kept) selection.addRange(kept);
		});
		selection.collapse(document.body, 0);
		open(() => <Dialog label="Approval" />);
		expect(selection.rangeCount).toBe(0);
		cleanup();

		const text = document.body.appendChild(document.createElement("p"));
		text.textContent = "copy me";
		terminal.input.blur();
		selection.selectAllChildren(text);
		render(() => <Dialog label="Approval" />);
		expect(selection.toString()).toBe("copy me");
		text.remove();
	});

	// Catches: a page alert, also in a hidden tab, takes Tab from every terminal of the window.
	it("a page dialog of a browser tab handles only the keys typed in it", () => {
		const replies: boolean[] = [];
		open(() => <PageDialog kind="confirm" origin="site.test" message="Leave?" onReply={(ok) => replies.push(ok)} />);

		press("x", "Tab", "y", "Tab", "z");
		expect(document.activeElement).toBe(screen.getByRole("button", { name: "OK" }));
		terminal.input.focus();
		press("Tab", "s", "Escape");
		expect(terminal.pty).toBe("lTabsEscape");
		expect(replies).toEqual([]);

		screen.getByRole("button", { name: "OK" }).focus();
		press("Escape");
		expect(replies).toEqual([false]);
	});

	// Catches: Stories remembers a button of the removed Workflows dialog, and its close loses the focus.
	it("Stories opened from Workflows returns the focus to the terminal", () => {
		workflowsUi.open("/repo");
		open(() => (
			<>
				<Show when={workflowsUi.visible()}>
					<WorkflowsDialog project="/repo" onClose={workflowsUi.close} />
				</Show>
				<Show when={storiesUi.visible()}>
					<Dialog label="Stories" />
				</Show>
			</>
		));
		const link = screen.getByRole("button", { name: "Plans and stories" });
		link.focus();
		press("Enter");
		expect(screen.getAllByRole("dialog").map((dialog) => dialog.ariaLabel)).toEqual(["Stories"]);
		expect(storiesUi.project()).toBe("/repo");

		storiesUi.close();
		expect(document.activeElement).toBe(terminal.input);
	});

	type Focusable = { focus: () => void };
	const draft = createPromptDraft();
	// Catches: a terminal that becomes active behind a dialog, or its composer, takes the typed text.
	it.each<[string, (ref: (input: Focusable) => void) => JSX.Element, string]>([
		[
			"terminal",
			(ref) => <CanvasTerminal sessionId="s" terminalId="t" onRef={ref} />,
			"[data-terminal-container] input",
		],
		[
			"composer",
			(ref) => (
				<ComposeControl
					label="Message"
					placeholder="Message"
					ref={ref}
					port={{ draft: () => draft, identity: () => "", send: () => true }}
				/>
			),
			".cm-content",
		],
	])("a %s that asks for the focus behind a dialog gets it on close", async (_name, behind, field) => {
		mockInvoke.mockImplementation(async () => null);
		const paint = new Proxy({} as Record<string, unknown>, {
			get: (set, key: string) => set[key] ?? (() => ({ width: 8 })),
		});
		vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(paint as never);
		const observer = class {
			observe() {}
			disconnect() {}
		};
		vi.stubGlobal("ResizeObserver", observer);
		vi.stubGlobal("IntersectionObserver", observer);
		vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: none, removeEventListener: none }));
		Object.defineProperty(document, "fonts", { configurable: true, value: { load: async () => [] } });

		let asking: Focusable | undefined;
		const { container } = open(() => (
			<>
				{behind((input) => {
					asking = input;
				})}
				<Show when={errorLogStore.state.isOpen}>
					<Dialog label="Log" />
				</Show>
			</>
		));
		await waitFor(() => expect(asking).toBeDefined());
		errorLogStore.open();
		asking?.focus();
		expect(document.activeElement).toBe(screen.getByRole("dialog"));

		errorLogStore.close();
		expect(document.activeElement).toBe(container.querySelector(field));
	});

	// Catches: Enter repeats the focused category button instead of inserting the selected prompt.
	it("Down and Enter insert the selected prompt after a category button had the focus", async () => {
		const inserted: string[] = [];
		vi.mocked(terminalsStore.getActive).mockReturnValue({
			sessionId: "s1",
			ref: { openComposeWithText: (text: string) => inserted.push(text) },
		} as never);
		registerTauriCommand("extract_prompt_variables", () => []);
		registerTauriCommand("process_prompt_content", (args) => args?.content);
		let saved = false;
		registerTauriCommand("save_prompt_library", () => {
			saved = true;
		});
		await promptLibraryStore.hydrate();
		for (const name of ["first", "second"])
			promptLibraryStore.createPrompt({ name, content: name, category: "custom", isFavorite: false });
		open(() => <PromptDrawer />, promptLibraryStore.openDrawer);
		const category = screen.getByRole("button", { name: "Custom" });
		category.focus();
		press("Enter");
		expect(category.ariaPressed).toBe("true");

		const listed = screen.getAllByText(/^(first|second)$/).map((name) => name.textContent?.replace("inject", ""));
		press("ArrowDown", "Enter");
		await waitFor(() => expect(inserted).toEqual([listed[1]]));
		// The store saves on a timer that must not outlive the test.
		await waitFor(() => expect(saved).toBe(true));
	});
});
