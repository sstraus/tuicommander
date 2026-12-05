// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import type { AcpTranscriptEntry } from "../../stores/acpTranscript";

const clipboard = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
vi.mock("../../utils/clipboard", () => ({ writeClipboard: clipboard }));
afterEach(() => {
	cleanup();
	clipboard.mockClear();
});

function chat(entries: AcpTranscriptEntry[], agent = "claude") {
	return render(() => (
		<Transcript entries={() => entries} busy={() => false} emptyMessage="Empty" terminalAgent={agent} />
	));
}

// Catches: ordinary multiline prose mistaken for terminal output, or real pasted output left uncollapsed.
it("keeps ordinary multiline prose as prose while collapsing and expanding terminal output", async () => {
	const prose = "Please read this carefully.\nThen describe the result.\nKeep the explanation short.";
	const { queryByRole, container } = chat([{ id: "u", kind: "user", text: prose }]);
	expect(queryByRole("button", { name: /more lines/ })).toBeNull();
	expect(container.textContent).toContain(prose);
	cleanup();
	const output = chat([
		{
			id: "u",
			kind: "user",
			text: "Check this:\nBash(cat result.txt)\n  ⎿ RESULT complete\n  next_since=123\n  exit=0",
		},
	]);
	expect(output.container.querySelector("pre")?.textContent).toBe("Bash(cat result.txt)\n  ⎿ RESULT complete");
	await fireEvent.click(output.getByRole("button", { name: "Show 2 more lines" }));
	expect(output.container.querySelector("pre")?.textContent).toContain("exit=0");
});

// Catches: separate answer blocks creating separate cards, Copy dropping later paragraphs, or merging across human turns.
it("copies all marked answer blocks in one turn without merging the next turn", async () => {
	const { getAllByRole, container } = chat([
		{ id: "a", kind: "agent", text: "💬 First answer." },
		{ id: "t", kind: "tool", call: { toolCallId: "t", title: "Read: result.txt", status: "completed" } },
		{ id: "b", kind: "agent", text: "💬 Second answer.\n\n💬 Third paragraph." },
		{ id: "u", kind: "user", text: "Next question" },
		{ id: "c", kind: "agent", text: "💬 Next answer." },
	]);
	await Promise.resolve();
	expect(container.querySelectorAll("[data-answer-card]")).toHaveLength(2);
	const copies = getAllByRole("button", { name: "Assistant message actions" });
	expect(copies).toHaveLength(2);
	await fireEvent.click(copies[0]);
	await fireEvent.click(screen.getByRole("menuitem", { name: "Copy message" }));
	expect(clipboard).toHaveBeenCalledWith("First answer.\n\nSecond answer.\n\nThird paragraph.");
});

// Catches: raw Bash commands obscuring descriptions or non-Claude tools borrowing Claude descriptions.
it("keeps the collapsed tool row while using Claude Bash descriptions and non-Claude title fallbacks", () => {
	const entries: AcpTranscriptEntry[] = [
		{
			id: "t0",
			kind: "tool",
			call: {
				toolCallId: "t0",
				title: "Bash: cat result.txt",
				rawInput: { description: "Inspect result" },
				status: "completed",
			},
		},
		{
			id: "t1",
			kind: "tool",
			call: {
				toolCallId: "t1",
				title: "Read: report.md",
				rawInput: { description: "Do not use this" },
				status: "completed",
			},
		},
	];
	const claude = chat(entries);
	expect(claude.container.querySelector("summary")?.textContent).toContain(
		"2 tool calls ›Inspect result · Read: report.md",
	);
	expect(claude.container.querySelector("details")?.open).toBe(false);
	cleanup();
	const grok = chat(entries, "grok");
	expect(grok.container.querySelector("summary")?.textContent).toContain("Bash: cat result.txt · Read: report.md");
	expect(grok.container.querySelector("summary")?.textContent).not.toContain("Inspect result");
});

// Catches: mail wakes leaving visible chat rows, or hiding interruptions and real user text with them.
it("hides the exact inbox wake and leaves other notices and quoted text alone", () => {
	const notice = chat([{ id: "n", kind: "user", text: "[TUIC] message available — read it with: agent action=inbox" }]);
	expect(notice.container.querySelector('[aria-label="Chat transcript"]')?.textContent).toBe("");
	// Rows live in the transcript's content wrapper, which the bottom-follow ResizeObserver watches.
	expect(notice.container.querySelector('[aria-label="Chat transcript"]')?.firstElementChild?.children).toHaveLength(0);
	cleanup();
	const { getAllByRole, container } = chat([
		{ id: "i1", kind: "user", text: "[Request interrupted by user for tool use]" },
		{ id: "i2", kind: "user", text: "[Request interrupted by user]" },
		{ id: "u", kind: "user", text: "Explain [TUIC] message available" },
	]);
	expect(getAllByRole("note").map((note) => note.textContent)).toEqual([
		"[Request interrupted by user for tool use]",
		"[Request interrupted by user]",
	]);
	expect(container.textContent).toContain("Explain [TUIC] message available");
	expect(container.querySelectorAll('button[aria-label="User message actions"]')).toHaveLength(1);
});

// Catches: inventing tool descriptions when Bash has no usable description.
it.each([undefined, "", "   ", 42])("keeps Bash's backend title for unusable description %s", (description) => {
	const { container } = chat([
		{
			id: "t",
			kind: "tool",
			call: { toolCallId: "t", title: "Bash: pwd", rawInput: { description }, status: "completed" },
		},
	]);
	expect(container.querySelector("summary")?.textContent).toContain("Bash: pwd");
});

// Catches: requiring Claude markers for other adapters, or folding intermediate status into the answer copy.
it("groups unmarked Codex replies while keeping tool-followed status outside the card", async () => {
	const { container, getAllByRole } = chat(
		[
			{ id: "s", kind: "agent", text: "Checking files." },
			{ id: "t", kind: "tool", call: { toolCallId: "t", title: "shell: pwd", status: "completed" } },
			{ id: "a", kind: "agent", text: "First result." },
			{ id: "b", kind: "agent", text: "Second result." },
		],
		"codex",
	);
	const card = container.querySelector("[data-answer-card]");
	expect(card?.textContent).toContain("First result.");
	expect(card?.textContent).toContain("Second result.");
	expect(card?.textContent).not.toContain("Checking files.");
	expect(container.querySelectorAll('[role="separator"]')).toHaveLength(0);
	await fireEvent.click(getAllByRole("button", { name: "Assistant message actions" }).at(-1)!);
	await fireEvent.click(screen.getByRole("menuitem", { name: "Copy message" }));
	expect(clipboard).toHaveBeenCalledWith("First result.\n\nSecond result.");
});

// Catches: terminalAnswerRows handing <For> a fresh row object per recompute, so every earlier answer is rebuilt on each append.
it("keeps an earlier answer's DOM node when the transcript grows, while the last answer keeps streaming", async () => {
	const first: AcpTranscriptEntry = { id: "a", kind: "agent", text: "💬 First answer." };
	const second: AcpTranscriptEntry = { id: "b", kind: "agent", text: "💬 Second" };
	const [entries, setEntries] = createSignal<AcpTranscriptEntry[]>([
		first,
		{ id: "u", kind: "user", text: "Next question" },
		second,
	]);
	const { container } = render(() => (
		<Transcript entries={entries} busy={() => false} emptyMessage="Empty" terminalAgent="claude" />
	));
	await Promise.resolve();
	const before = container.querySelector("#markdown-content");
	expect(before?.textContent).toContain("First answer.");
	setEntries([
		first,
		{ id: "u", kind: "user", text: "Next question" },
		{ ...second, text: "💬 Second answer, longer." },
	]);
	await Promise.resolve();
	const roots = container.querySelectorAll("#markdown-content");
	expect(roots[0]).toBe(before);
	expect(roots[1].textContent).toContain("Second answer, longer.");
});

// Catches: a running turn drawing each status line as an answer card that the next tool call
// demotes again (the text jumps 16px in and out), or a marked answer losing its card while busy.
it("keeps unmarked trailing text out of the card until the turn stops working", async () => {
	const [busy, setBusy] = createSignal(true);
	const [entries, setEntries] = createSignal<AcpTranscriptEntry[]>([
		{ id: "u", kind: "user", text: "Do it" },
		{ id: "t", kind: "tool", call: { toolCallId: "t", title: "Bash: make", status: "completed" } },
		{ id: "s", kind: "agent", text: "Final full validation once." },
	]);
	const { container } = render(() => (
		<Transcript entries={entries} busy={busy} emptyMessage="Empty" terminalAgent="claude" />
	));
	await Promise.resolve();
	expect(container.textContent).toContain("Final full validation once.");
	expect(container.querySelector("[data-answer-card]")).toBeNull();
	setBusy(false);
	expect(container.querySelector("[data-answer-card]")?.textContent).toContain("Final full validation once.");
	setBusy(true);
	setEntries([...entries().slice(0, 2), { id: "s", kind: "agent", text: "💬 Done already." }]);
	expect(container.querySelector("[data-answer-card]")?.textContent).toContain("Done already.");
});

// Catches: the hover-only action row reserving a blank line under every one-line status message,
// or overlapping text on touch screens where the actions are always visible.
it.each([false, true])("takes status-message actions out of the flow on desktop only (mobile=%s)", async (mobile) => {
	const css = readFileSync("src/components/AIChatPanel/AIChatPanel.module.css", "utf8");
	const style = document.createElement("style");
	style.textContent = (css.replace(/\/\*[\s\S]*?\*\//g, "").match(/[^{}]+\{[^{}]*\}/g) ?? [])
		.filter((rule) => rule.trim().startsWith(".messageList[data-terminal-chat]"))
		.map((rule) => rule.replace(/:global\((.*)\)/g, "$1"))
		.join("\n");
	document.head.append(style);
	try {
		const { container } = render(() => (
			<Transcript
				entries={() => [
					{ id: "s", kind: "agent", text: "Now M5 edit:" },
					{ id: "t", kind: "tool", call: { toolCallId: "t", title: "Edit: a.go", status: "completed" } },
				]}
				busy={() => false}
				emptyMessage="Empty"
				terminalAgent="claude"
				mobile={mobile}
			/>
		));
		const actions = container.querySelector("[data-intermediate] > .replyActions");
		expect(actions).not.toBeNull();
		expect(getComputedStyle(actions!).position === "absolute").toBe(!mobile);
	} finally {
		style.remove();
	}
});

// Settle the shared UI persistence owner imported by the control utilities.
import { activityStore } from "../../stores/activityStore";

beforeAll(() => activityStore.hydrate());
