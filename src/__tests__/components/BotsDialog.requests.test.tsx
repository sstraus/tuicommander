// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BotsDialog } from "../../components/Bots/BotsDialog";
import { NeedsYou } from "../../mobile/components/NeedsYou";
import { acpTranscript } from "../../stores/acpTranscript";
import { botsUi } from "../../stores/botsUi";
import { waitingItemsStore } from "../../stores/waitingItems";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

const permission = (bot: string, session: string, title: string) => ({
	item: {
		id: `acp:request-${bot}`,
		kind: "acp_permission",
		title: `${bot} › Run MCP tool?`,
		detail: "Native permission request",
		options: [],
		project: "/repo",
		planId: null,
		story: null,
		bot: { id: bot, name: bot },
		target: { type: "acp", connectionId: `connection-${bot}`, sessionId: session, requestId: `request-${bot}` },
	},
	interaction: {
		kind: "permission",
		requestId: `request-${bot}`,
		sessionId: session,
		request: {
			sessionId: session,
			title,
			options: [
				{ optionId: "once", name: "Allow", kind: "allow_once" },
				{ optionId: "no", name: "Cancel", kind: "reject_once" },
			],
		},
	},
});
const own = permission("bot-a", "session-a", "Allow the server to run tool agent?");
const other = permission("bot-b", "session-b", "Request of another bot");

const question = (id: string, field: string) => ({
	item: {
		...own.item,
		id: `acp:${id}`,
		kind: "acp_question",
		target: { ...own.item.target, requestId: id },
	},
	interaction: {
		kind: "elicitation",
		requestId: id,
		sessionId: "session-a",
		request: {
			sessionId: "session-a",
			message: `Question ${id}`,
			mode: "form",
			requestedSchema: { type: "object", properties: { answer: { type: "string", title: field } } },
		},
	},
});

let open: (typeof own | ReturnType<typeof question>)[];
let answers: unknown[];
let readFails: boolean;

beforeEach(() => {
	acpTranscript.reset();
	waitingItemsStore._resetForTest();
	open = [own, other];
	answers = [];
	readFails = false;
	registerTauriCommand("list_bots", () => [{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} }]);
	registerTauriCommand("bot_history", () => ({
		sections: [
			{
				key: "session-a",
				anchor: null,
				sessionId: "session-a",
				createdMs: 0,
				divider: null,
				items: [
					{
						kind: "event",
						frame: {
							kind: "event",
							connectionId: "connection-bot-a",
							generation: 1,
							sequence: 1,
							sessionId: "session-a",
							turnId: "turn-a",
							event: {
								kind: "sessionUpdate",
								update: {
									sessionUpdate: "tool_call_update",
									toolCallId: "call-a",
									title: "agent",
									status: "in_progress",
								},
							},
						},
					},
				],
			},
		],
		nextSeq: 2,
		from: 1,
		earlier: null,
	}));
	registerTauriCommand("acp_connection_snapshot", () => ({ connectionId: "connection-bot-a", attachments: [] }));
	registerTauriCommand("boss_attention", () => {
		if (readFails) throw new Error("read failed");
		return {
			items: open.map((request) => request.item),
			health: [],
			warnings: [],
			fabbrica: { state: "absent", console: null },
		};
	});
	registerTauriCommand("acp_pending_interactions", (args) =>
		open
			.filter((request) => request.item.target.connectionId === args?.connectionId)
			.map((request) => request.interaction),
	);
	registerTauriCommand("acp_respond_permission", (args) => {
		answers.push(args);
		open = open.filter((request) => request.interaction.requestId !== args?.requestId);
	});
	registerVoidTauriCommands("bot_mark_read");
});
afterEach(() => {
	cleanup();
	waitingItemsStore._resetForTest();
});

// Catches: the bot waits for a permission and its own conversation shows only a running tool call.
it("shows the open request of this bot in its conversation and answers it there", async () => {
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	const conversation = within(await screen.findByRole("region", { name: "Bots" }));
	expect(await conversation.findByText("Allow the server to run tool agent?")).toBeTruthy();
	expect(screen.queryByText("Request of another bot")).toBeNull();

	fireEvent.click(conversation.getByRole("button", { name: "Allow" }));
	await waitFor(() => expect(screen.queryByText("Allow the server to run tool agent?")).toBeNull());
	expect(answers).toEqual([
		expect.objectContaining({
			connectionId: "connection-bot-a",
			requestId: "request-bot-a",
			outcome: { outcome: "selected", optionId: "once" },
		}),
	]);
});

// Catches: a second request redraws the first card while the user types an answer in it.
it("keeps the typed answer and the focus when another request arrives", async () => {
	open = [question("q1", "First answer")];
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	const field = (await screen.findByLabelText("First answer")) as HTMLInputElement;
	field.focus();
	fireEvent.input(field, { target: { value: "half an ans" } });
	let left = 0;
	field.addEventListener("blur", () => left++);

	open = [...open, question("q2", "Second answer")];
	await waitingItemsStore.refresh();
	await screen.findByLabelText("Second answer");
	expect(document.activeElement).toBe(field);
	expect(left).toBe(0);
	expect(field.value).toBe("half an ans");
});

// Catches: an answer given on the phone is recorded as given in the browser.
it("records the phone as the source of an answer given there", async () => {
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} compactMenu={{ items: [], onSelect: () => {} }} />);
	fireEvent.click(await screen.findByRole("button", { name: "Allow" }));
	await waitFor(() => expect(answers).toEqual([expect.objectContaining({ source: "phone" })]));
});

// Catches: one failed read of the waiting list removes the card and the answer typed in it.
it("keeps the typed answer when a read of the waiting list fails", async () => {
	open = [question("q1", "First answer")];
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	const field = (await screen.findByLabelText("First answer")) as HTMLInputElement;
	field.focus();
	fireEvent.input(field, { target: { value: "half an ans" } });

	readFails = true;
	await waitingItemsStore.refresh();
	expect(waitingItemsStore.failed()).toBe(true);
	expect(document.activeElement).toBe(field);
	readFails = false;
	await waitingItemsStore.refresh();
	expect(waitingItemsStore.failed()).toBe(false);
	expect(screen.getByLabelText("First answer")).toBe(field);
	expect(document.activeElement).toBe(field);
	expect(field.value).toBe("half an ans");
});

const PhoneNeedsYou = () => {
	const [listOpen, setListOpen] = createSignal(true);
	return (
		<NeedsYou
			open={listOpen()}
			onClose={() => setListOpen(false)}
			sessions={[]}
			onNavigate={() => {}}
			onProgress={() => {}}
			onSettings={() => {}}
		/>
	);
};

// Catches: the phone shows the same request twice, in the open Needs you list and in the conversation.
it("leaves the request to the Needs you list of the phone while that list is open", async () => {
	open = [own];
	render(() => (
		<>
			<PhoneNeedsYou />
			<BotsDialog botId="bot-a" onClose={() => {}} compactMenu={{ items: [], onSelect: () => {} }} />
		</>
	));
	const conversation = within(await screen.findByRole("region", { name: "Bots" }));
	const list = within(await screen.findByRole("dialog", { name: "Needs you" }));
	const title = "Allow the server to run tool agent?";
	await waitFor(() => expect(screen.getAllByText(title)).toHaveLength(1));
	expect(list.getByText(title)).toBeTruthy();
	expect(conversation.queryByText(title)).toBeNull();

	fireEvent.click(list.getByRole("button", { name: "Close Needs you" }));
	expect(await conversation.findByText(title)).toBeTruthy();
	expect(screen.getAllByText(title)).toHaveLength(1);
});

// Catches: a failed read moves the request of the open list into the conversation, and the next read takes it away
// with the answer typed there.
it("does not move a request of the open Needs you list into the conversation when a read fails", async () => {
	open = [own];
	render(() => (
		<>
			<PhoneNeedsYou />
			<BotsDialog botId="bot-a" onClose={() => {}} compactMenu={{ items: [], onSelect: () => {} }} />
		</>
	));
	const conversation = within(await screen.findByRole("region", { name: "Bots" }));
	const title = "Allow the server to run tool agent?";
	await conversation.findByText(/tool call/);
	await screen.findByText(title);

	readFails = true;
	await waitingItemsStore.refresh();
	await new Promise((resolve) => setTimeout(resolve, 20));
	expect(waitingItemsStore.failed()).toBe(true);
	expect(conversation.queryByText(title)).toBeNull();

	readFails = false;
	await waitingItemsStore.refresh();
	expect(await screen.findAllByText(title)).toHaveLength(1);
	expect(conversation.queryByText(title)).toBeNull();
	fireEvent.click(screen.getByRole("button", { name: "Close Needs you" }));
	expect(await conversation.findByText(title)).toBeTruthy();
});

// Catches: an answered request keeps its buttons while the waiting list cannot be read, and a second press fails.
it("removes an answered request when the next read of the waiting list fails", async () => {
	render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
	const allow = await screen.findByRole("button", { name: "Allow" });
	readFails = true;
	fireEvent.click(allow);
	await waitFor(() => expect(waitingItemsStore.failed()).toBe(true));
	expect(answers).toHaveLength(1);
	expect(screen.queryByText("Allow the server to run tool agent?")).toBeNull();
	expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
});

describe("scroll to a request", () => {
	const END = 1000;
	const nextFrames = () => new Promise((resolve) => setTimeout(resolve, 60));
	const page = () => document.querySelector<HTMLElement>(".history")!;
	const scrollTo = (top: number) => {
		page().scrollTop = top;
		fireEvent.scroll(page());
	};
	const show = async (requests: typeof open) => {
		open = requests;
		render(() => <BotsDialog botId="bot-a" onClose={() => {}} />);
		await screen.findByText(/tool call/);
		await nextFrames();
	};
	const arrive = async () => {
		open = [own];
		await waitingItemsStore.refresh();
		await screen.findByText("Allow the server to run tool agent?");
		await nextFrames();
	};
	beforeEach(() => {
		vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(END);
		vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(300);
	});
	afterEach(() => vi.restoreAllMocks());

	it("shows a request that waits when the conversation opens", async () => {
		await show([own]);
		await screen.findByText("Allow the server to run tool agent?");
		await waitFor(() => expect(page().scrollTop).toBe(END));
	});

	it("follows a new request when the user is at the end", async () => {
		await show([]);
		scrollTo(700);
		await arrive();
		expect(page().scrollTop).toBe(END);
	});

	it("shows the waiting request after a change of bot, also when the emptied page reports a late scroll", async () => {
		registerTauriCommand("list_bots", () => [
			{ id: "bot-c", name: "Other", triggersPaused: false, runConfig: {} },
			{ id: "bot-a", name: "Ops", triggersPaused: false, runConfig: {} },
		]);
		open = [own];
		botsUi.select("bot-c");
		render(() => <BotsDialog onClose={() => {}} />);
		await screen.findByText(/tool call/);
		await nextFrames();
		scrollTo(200);

		// The browser reports the scroll of the emptied page when the new history is drawn and its request is still read.
		registerTauriCommand("acp_pending_interactions", async () => {
			scrollTo(0);
			await nextFrames();
			return [own.interaction];
		});
		botsUi.select("bot-a");
		await screen.findByText("Allow the server to run tool agent?");
		await waitFor(() => expect(page().scrollTop).toBe(END));
	});

	it("leaves the page alone when the user reads older history", async () => {
		await show([]);
		scrollTo(200);
		await arrive();
		expect(page().scrollTop).toBe(200);
	});

	it("leaves the page alone when the conversation opened at its top and nobody scrolled", async () => {
		await show([]);
		await arrive();
		expect(page().scrollTop).toBe(0);
	});

	it("leaves the page alone while the user types", async () => {
		await show([question("q1", "First answer")]);
		const field = (await screen.findByLabelText("First answer")) as HTMLInputElement;
		scrollTo(700);
		field.focus();
		fireEvent.input(field, { target: { value: "half" } });
		open = [...open, own];
		await waitingItemsStore.refresh();
		await screen.findByText("Allow the server to run tool agent?");
		await nextFrames();
		expect(page().scrollTop).toBe(700);
	});
});
