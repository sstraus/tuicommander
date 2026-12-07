import { readFileSync } from "node:fs";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const DIR = "browser-extension/design-mode";
type Msg = Record<string, any>;
type Handler = (message: Msg) => unknown | Promise<unknown>;

const agents = [
	{ sessionId: "a", label: "Claude · alpha" },
	{ sessionId: "b", label: "Codex · beta" },
];
const idle = { agentState: "idle", shellState: "idle", awaitingInput: false };
const agentText = (text: string, messageId = "m1") => ({
	sessionUpdate: "agent_message_chunk",
	messageId,
	content: { type: "text", text },
});
const read = (updates: unknown[], extra: Msg = {}) => ({
	epoch: 1,
	nextSeq: updates.length,
	reset: false,
	updates,
	state: idle,
	...extra,
});

// Loads the shipped scripts the way the panel page does: classic scripts in order, chrome as the only global.
function mountChat(handlers: Record<string, Handler>, hidden = false) {
	const html = readFileSync(`${DIR}/panel.html`, "utf8");
	document.body.innerHTML = html.slice(html.indexOf("<body>") + 6, html.indexOf("<script"));
	const calls: Msg[] = [];
	let inflightWaits = 0;
	let maxInflightWaits = 0;
	const chrome = {
		runtime: {
			sendMessage: vi.fn(async (message: Msg) => {
				calls.push(message);
				const handler = handlers[message.kind];
				if (message.kind === "chat_wait") maxInflightWaits = Math.max(maxInflightWaits, (inflightWaits += 1));
				try {
					return { ok: true, result: await handler?.(message) };
				} catch (error) {
					return { ok: false, error: (error as Error).message };
				} finally {
					if (message.kind === "chat_wait") inflightWaits -= 1;
				}
			}),
		},
	};
	for (const file of ["markdown.js", "chatLog.js", "chat.js"])
		new Function("chrome", readFileSync(`${DIR}/${file}`, "utf8"))(chrome);
	const view = document.getElementById("chat-view") as HTMLElement;
	view.hidden = hidden;
	return { chrome, calls, view, maxWaits: () => maxInflightWaits, chat: (globalThis as any).TuicChat };
}
const waitsOf = (calls: Msg[]) => calls.filter((c) => c.kind === "chat_wait");
const sendsOf = (calls: Msg[]) => calls.filter((c) => c.kind === "chat_send");
const log = () => document.getElementById("chat-log") as HTMLElement;
const input = () => document.getElementById("chat-input") as HTMLTextAreaElement;
const type = (text: string) => {
	input().value = text;
	input().dispatchEvent(new Event("input", { bubbles: true }));
};
const key = (init: KeyboardEventInit) => {
	const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
	input().dispatchEvent(event);
	return event;
};
const open: Array<Array<(value: unknown) => void>> = [];
const pending = () => {
	const waiters: Array<(value: unknown) => void> = [];
	open.push(waiters);
	return { waiters, wait: () => new Promise((resolve) => waiters.push(resolve)) };
};

beforeEach(() => {
	delete (globalThis as any).TuicChat;
});
// A long poll left pending would outlive the test: hide the view so no new one starts, then release the held ones.
afterEach(async () => {
	(document.getElementById("chat-view") as HTMLElement | null)?.setAttribute("hidden", "");
	await new Promise((resolve) => setTimeout(resolve, 0));
	for (const waiters of open.splice(0)) for (const release of waiters) release(read([]));
	await new Promise((resolve) => setTimeout(resolve, 0));
	document.body.innerHTML = "";
});

// Catches: agent or page text assigned to innerHTML, so markup in a message is parsed and runs.
it("markup_in_agent_text_stays_literal_and_unsafe_links_are_dropped", async () => {
	const hostile =
		'<img src=x onerror="window.__pwn=1"><script>window.__pwn=2</script> **bold** [bad](javascript:alert(1)) [good](https://example.com/x)';
	const { chat } = mountChat({ chat_read: () => read([agentText(hostile)]), chat_wait: pending().wait }, false);
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(log().textContent).toContain("bold"));

	expect(log().querySelector("img, script")).toBeNull();
	expect((globalThis as any).__pwn).toBeUndefined();
	expect(log().textContent).toContain('<img src=x onerror="window.__pwn=1">');
	expect(log().querySelector("strong")?.textContent).toBe("bold");
	const links = Array.from(log().querySelectorAll("a"));
	expect(links.map((a) => a.getAttribute("href"))).toEqual(["https://example.com/x"]);
	expect(links[0].rel).toContain("noopener");
});

// Catches: a code block without its copy button, or one that copies the rendered label instead of the code.
it("code_block_has_a_copy_button_with_the_code", async () => {
	const writeText = vi.fn(async () => {});
	Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
	const { chat } = mountChat({
		chat_read: () => read([agentText("Run:\n```\nls -la\n```\n")]),
		chat_wait: pending().wait,
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(log().querySelector("pre.code")).not.toBeNull());
	(log().querySelector("pre.code .cp") as HTMLButtonElement).click();
	expect(writeText).toHaveBeenCalledWith("ls -la");
});

// Catches: a reset appended to the held log instead of replacing it, duplicating the whole conversation.
it("reset_replaces_the_log_instead_of_appending", async () => {
	const waiters = pending();
	const more = pending();
	let step = 0;
	const { chat } = mountChat({
		chat_read: () => read([agentText("first"), agentText("second", "m2")], { nextSeq: 2 }),
		chat_wait: () => (step++ === 0 ? waiters.wait() : more.wait()),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(log().querySelectorAll(".agent")).toHaveLength(2));
	await vi.waitFor(() => expect(waiters.waiters).toHaveLength(1));
	waiters.waiters[0](read([agentText("only", "m9")], { reset: true, epoch: 2, nextSeq: 1 }));
	await vi.waitFor(() => expect(log().textContent).toContain("only"));
	expect(log().querySelectorAll(".agent")).toHaveLength(1);
	expect(log().textContent).not.toContain("first");
});

// Catches: switching agent or re-showing the view starting a second long poll beside the first.
it("only_one_chat_wait_is_in_flight", async () => {
	const waiters = pending();
	const { chat, view, maxWaits, calls } = mountChat(
		{
			chat_read: () => {
				waiters.waiters.at(-1)?.(read([]));
				return read([]);
			},
			chat_cancel: () => {
				waiters.waiters.at(-1)?.(read([]));
				return {};
			},
			chat_wait: waiters.wait,
		},
		true,
	);
	chat.update({ agents, armedSessionId: "a" });
	view.hidden = false;
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(1));
	(document.getElementById("chat-agent") as HTMLSelectElement).value = "b";
	document.getElementById("chat-agent")!.dispatchEvent(new Event("change"));
	view.hidden = true;
	await Promise.resolve();
	view.hidden = false;
	await new Promise((resolve) => setTimeout(resolve, 20));
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(2));
	expect(maxWaits()).toBe(1);
});

// Catches: old-generation wait serialization delaying the new agent's live update.
it("switching_agent_receives_live_updates_before_the_old_wait_timeout", async () => {
	const waiters = pending();
	let oldGeneration: Msg | undefined;
	let cancelled = false;
	const { chat, calls } = mountChat({
		chat_read: (message) => {
			if (message.sessionId === "b") {
				expect(message.pollOwner).toBe(oldGeneration?.pollOwner);
				expect(message.pollGeneration).toBeGreaterThan(oldGeneration?.pollGeneration);
				cancelled = true;
				waiters.waiters[0](read([agentText("stale alpha response")]));
			}
			return read([]);
		},
		chat_wait: (message) => {
			if (message.sessionId === "a") oldGeneration = message;
			return waiters.wait();
		},
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(1));
	const picker = document.getElementById("chat-agent") as HTMLSelectElement;
	picker.value = "b";
	picker.dispatchEvent(new Event("change"));
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(2));
	expect(cancelled).toBe(true);
	expect(waitsOf(calls)[1].sessionId).toBe("b");
	waiters.waiters[1](read([agentText("live update from beta")]));
	await vi.waitFor(() => expect(log().textContent).toContain("live update from beta"));
	expect(log().textContent).not.toContain("stale alpha response");
	picker.value = "a";
	picker.dispatchEvent(new Event("change"));
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(3));
	expect(log().textContent).not.toContain("stale alpha response");
});

// Catches: the long poll continuing while the Chat view is hidden, holding the host's transcript viewer open.
it("no_chat_wait_is_issued_while_chat_is_hidden", async () => {
	const waiters = pending();
	const { chat, view, calls } = mountChat({ chat_read: () => read([]), chat_wait: waiters.wait }, true);
	chat.update({ agents, armedSessionId: "a" });
	await new Promise((resolve) => setTimeout(resolve, 20));
	expect(waitsOf(calls)).toHaveLength(0);
	expect(calls.some((c) => c.kind === "chat_read")).toBe(true); // the tab badge stays current

	view.hidden = false;
	await vi.waitFor(() => expect(waitsOf(calls)).toHaveLength(1));
	view.hidden = true;
	await Promise.resolve();
	waiters.waiters[0](read([]));
	await new Promise((resolve) => setTimeout(resolve, 20));
	expect(waitsOf(calls)).toHaveLength(1);
});

// Catches: the delivery line always saying "Delivered now" (or always "Queued") whatever the idle gate answered.
it("delivery_line_follows_typed_or_queued", async () => {
	let typed = true;
	const { chat, calls } = mountChat({
		chat_read: () => read([]),
		chat_wait: pending().wait,
		chat_send: () => ({ typed, queued: typed ? 0 : 1 }),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(calls.some((c) => c.kind === "chat_read")).toBe(true));
	type("one");
	key({ key: "Enter" });
	await vi.waitFor(() => expect(log().querySelector(".queued")?.textContent).toBe("Delivered now"));
	typed = false;
	type("two");
	key({ key: "Enter" });
	await vi.waitFor(() =>
		expect(Array.from(log().querySelectorAll(".queued"), (n) => n.textContent)).toEqual([
			"Delivered now",
			"Queued for the next idle window",
		]),
	);
	expect(sendsOf(calls).map((c) => c.text)).toEqual(["one", "two"]);
	expect(new Set(sendsOf(calls).map((c) => c.idempotencyKey)).size).toBe(2);
});

// Catches: an option button sending its label (or index) instead of the key the agent's dialog accepts.
it("option_click_sends_the_dialog_key_or_the_card_number", async () => {
	const live = {
		agentState: "awaiting_input",
		awaitingInput: true,
		questionText: "Room?",
		choicePrompt: {
			title: "Which room?",
			options: [
				{ key: "1", label: "Indoor" },
				{ key: "y", label: "Garden terrace" },
			],
		},
	};
	const waiters = pending();
	const { chat, calls } = mountChat({
		chat_read: () => read([], { state: live }),
		chat_wait: waiters.wait,
		chat_send: () => ({ typed: true }),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(document.querySelectorAll("#chat-question .opt")).toHaveLength(2));
	expect(document.getElementById("chat-banner")!.hidden).toBe(false);
	expect(document.getElementById("chat-count")!.classList.contains("attn")).toBe(true);
	(document.querySelectorAll("#chat-question .opt")[1] as HTMLButtonElement).click();
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(1));
	expect(sendsOf(calls)[0].text).toBe("y");

	await vi.waitFor(() => expect(waiters.waiters).toHaveLength(1));
	waiters.waiters[0](
		read([], {
			state: {
				agentState: "awaiting_input",
				awaitingInput: true,
				questionCard: {
					request_id: "r",
					kind: "questions",
					questions: [
						{ question: "Pick", options: [{ label: "Red" }, { label: "Blue" }], multi_select: false, free_text: false },
					],
				},
			},
		}),
	);
	await vi.waitFor(() => expect(document.getElementById("chat-question")!.textContent).toContain("Blue"));
	(document.querySelectorAll("#chat-question .opt")[1] as HTMLButtonElement).click();
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(2));
	expect(sendsOf(calls)[1].text).toBe("2");
});

// Catches: Shift+Enter sending the message instead of inserting a new line, and Enter not sending.
it("enter_sends_and_shift_enter_does_not", async () => {
	const { chat, calls } = mountChat({
		chat_read: () => read([]),
		chat_wait: pending().wait,
		chat_send: () => ({ typed: true }),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(input().disabled).toBe(false));
	type("hello");
	const shifted = key({ key: "Enter", shiftKey: true });
	expect(shifted.defaultPrevented).toBe(false);
	expect(sendsOf(calls)).toHaveLength(0);
	const plain = key({ key: "Enter" });
	expect(plain.defaultPrevented).toBe(true);
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(1));
	await vi.waitFor(() => expect(input().value).toBe(""));
});

// Catches: the composer draft of one agent lost or leaked into another when switching agent.
it("draft_is_kept_per_session_across_agent_switches", async () => {
	const { chat } = mountChat({ chat_read: () => read([]), chat_wait: pending().wait });
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(input().disabled).toBe(false));
	const picker = document.getElementById("chat-agent") as HTMLSelectElement;
	const pick = (id: string) => {
		picker.value = id;
		picker.dispatchEvent(new Event("change"));
	};
	type("draft for alpha");
	pick("b");
	expect(input().value).toBe("");
	type("draft for beta");
	pick("a");
	expect(input().value).toBe("draft for alpha");
	pick("b");
	expect(input().value).toBe("draft for beta");
});

// Catches: an agent without a transcript disabling the composer, or the notice staying silent.
it("transcript_unavailable_shows_a_notice_but_still_sends", async () => {
	const { chat, calls } = mountChat({
		chat_read: () => {
			throw new Error("transcript_unavailable: Cursor keeps no transcript");
		},
		chat_wait: pending().wait,
		chat_send: () => ({ typed: true }),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() =>
		expect(document.getElementById("chat-notice")!.textContent).toContain("Transcript not available"),
	);
	expect(waitsOf(calls)).toHaveLength(0);
	expect(input().disabled).toBe(false);
	type("still here");
	expect((document.getElementById("chat-send") as HTMLButtonElement).disabled).toBe(false);
	key({ key: "Enter" });
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(1));
	expect(sendsOf(calls)[0].text).toBe("still here");
});

// Catches: the Page toggle staying armed after a send, so every later message silently carries page context.
it("attach_applies_to_one_message_only", async () => {
	const { chat, calls } = mountChat({
		chat_read: () => read([]),
		chat_wait: pending().wait,
		chat_send: () => ({ typed: true }),
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(input().disabled).toBe(false));
	const [page, shot] = Array.from(document.querySelectorAll(".composer .row .btn.ghost")) as HTMLButtonElement[];
	page.click();
	shot.click();
	expect(page.getAttribute("aria-pressed")).toBe("false"); // one attachment kind at a time, like the host contract
	expect(shot.getAttribute("aria-pressed")).toBe("true");
	type("look");
	key({ key: "Enter" });
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(1));
	expect(sendsOf(calls)[0].attach).toBe("screenshot");
	await vi.waitFor(() => expect(shot.getAttribute("aria-pressed")).toBe("false"));
	type("again");
	key({ key: "Enter" });
	await vi.waitFor(() => expect(sendsOf(calls)).toHaveLength(2));
	expect(sendsOf(calls)[1].attach).toBeUndefined();
});

// Catches: reasoning and tool cards rendered open or without status, hiding the answer under internals.
it("thought_and_tool_cards_are_collapsed_with_status", async () => {
	const updates = [
		{ sessionUpdate: "agent_thought_chunk", messageId: "t", content: { type: "text", text: "pondering" } },
		{
			sessionUpdate: "tool_call_update",
			toolCallId: "c1",
			title: "browser click",
			status: "in_progress",
			locations: [{ path: "@e14" }],
		},
		{ sessionUpdate: "tool_call_update", toolCallId: "c1", status: "completed" },
		agentText("done"),
	];
	const { chat } = mountChat({
		chat_read: () => read(updates, { state: { ...idle, agentState: "working" } }),
		chat_wait: pending().wait,
	});
	chat.update({ agents, armedSessionId: "a" });
	await vi.waitFor(() => expect(log().querySelector("details.tool")).not.toBeNull());
	expect((log().querySelector("details.reason") as HTMLDetailsElement).open).toBe(false);
	const tool = log().querySelector("details.tool") as HTMLDetailsElement;
	expect(tool.open).toBe(false);
	expect(tool.querySelector(".nm")?.textContent).toBe("browser click");
	expect((tool.querySelector(".sd") as HTMLElement).dataset.status).toBe("completed");
	expect(log().querySelectorAll("details.tool")).toHaveLength(1); // the update merged into its card
	expect(document.getElementById("chat-working")).not.toBeNull();
});
