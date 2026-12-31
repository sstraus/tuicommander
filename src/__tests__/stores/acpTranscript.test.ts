import { beforeEach, describe, expect, it, vi } from "vitest";

import { acpTranscript, createAcpTranscript } from "../../stores/acpTranscript";
import type { AcpClientEvent, AcpStreamFrame } from "../../types/acp";

const SESSION = "01932d5e-0000-7000-8000-0000000000aa";
const OTHER = "01932d5e-0000-7000-8000-0000000000ab";

let sequence = 0;

type EventFrame = Extract<AcpStreamFrame, { kind: "event" }>;

function frame(event: AcpClientEvent, sessionId: string | null = SESSION): EventFrame {
	sequence += 1;
	return {
		kind: "event",
		connectionId: "01932d5e-0000-7000-8000-0000000000c1",
		generation: 1,
		sequence,
		sessionId,
		turnId: null,
		event,
	};
}

/** One `session/update`, in the shape the wire carries it. */
function update(body: Record<string, unknown>, sessionId: string | null = SESSION): EventFrame {
	return frame({ kind: "sessionUpdate", update: body } as unknown as AcpClientEvent, sessionId);
}

function text(body: string) {
	return { type: "text", text: body };
}

beforeEach(() => {
	sequence = 0;
	acpTranscript.reset();
});

// Two views replay the same session and chunks; resetting one must leave the other intact.
it("keeps independent transcript owners isolated for the same session", () => {
	const tab = createAcpTranscript();
	const dialog = createAcpTranscript();
	const frames = [
		update({ sessionUpdate: "agent_message_chunk", content: text("One ") }),
		update({ sessionUpdate: "agent_message_chunk", content: text("reply") }),
	];
	for (const view of [tab, dialog]) for (const frame of frames) view.applyFrame(frame);
	expect([tab.entries(SESSION), dialog.entries(SESSION)]).toEqual([
		[{ id: "e1", kind: "agent", text: "One reply" }],
		[{ id: "e1", kind: "agent", text: "One reply" }],
	]);
	dialog.clear(SESSION);
	expect([tab.entries(SESSION), dialog.entries(SESSION)]).toEqual([
		[{ id: "e1", kind: "agent", text: "One reply" }],
		[],
	]);
});

it("does not complete first-reply setup on a stopped partial reply or a silent turn", () => {
	const key = "tuic-ai-chat-first-reply";
	localStorage.removeItem(key);
	const reply = () => update({ sessionUpdate: "agent_message_chunk", content: text("Hello") });
	const start = () => acpTranscript.applyFrame(frame({ kind: "turnStarted" }));
	start();
	acpTranscript.applyFrame(reply());
	acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "cancelled", usage: null }));
	expect(localStorage.getItem(key)).toBeNull();
	start();
	acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));
	expect(localStorage.getItem(key)).toBeNull();
	start();
	acpTranscript.applyFrame(reply());
	acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));
	expect(localStorage.getItem(key)).toBe("1");
	localStorage.removeItem(key);
});

it("completes first-reply setup on a fresh replay only after a committed reply and the replay barrier", async () => {
	const key = "tuic-ai-chat-first-reply";
	localStorage.removeItem(key);
	vi.resetModules();
	const { acpTranscript } = await import("../../stores/acpTranscript");
	acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("Partial reply") }, OTHER));
	acpTranscript.applyFrame(update({ sessionUpdate: "replay_complete" }, OTHER));
	expect(localStorage.getItem(key)).toBeNull();
	acpTranscript.applyFrame(
		update({ sessionUpdate: "agent_message", messageId: "saved-reply", content: [text("Saved reply")] }),
	);
	expect(localStorage.getItem(key)).toBeNull();
	acpTranscript.applyFrame(update({ sessionUpdate: "replay_complete" }));
	expect(localStorage.getItem(key)).toBe("1");
	localStorage.removeItem(key);
});

describe("acpTranscript: ACP goals", () => {
	// Captured from installed Ego 0.4.20 via the attended ACP loopback fixture.
	const stoppedGoal = {
		objective: "Verify the fixture artifact",
		goalId: "01a22153-722b-7493-828f-0027690f3f5d",
		goalState: "active",
		goalStop: "goal check returned an invalid verdict",
		goalContinuationTurns: 0,
		goalStatus: "stopped",
	};
	const goalUpdate = {
		sessionUpdate: "session_info_update",
		_meta: Object.fromEntries(Object.entries(stoppedGoal).map(([key, value]) => [`it.straus.ego/${key}`, value])),
	};

	it("projects goal status separately from worklist and preserves it across unrelated updates", () => {
		acpTranscript.applyFrame(update(goalUpdate));
		acpTranscript.applyFrame(
			update({ sessionUpdate: "plan_update", plan: { type: "items", planId: "p1", entries: [] } }),
		);
		acpTranscript.applyFrame(update({ sessionUpdate: "session_info_update", title: "Renamed" }));
		expect(acpTranscript.goal(SESSION)).toEqual(stoppedGoal);
		expect(acpTranscript.goal(OTHER)).toBeNull();
	});

	it("restores goal status when the same conversation replays it on a new connection", () => {
		acpTranscript.applyFrame(update(goalUpdate));
		acpTranscript.applyFrame(update(goalUpdate, OTHER));
		acpTranscript.clear(SESSION);
		expect(acpTranscript.goal(SESSION)).toBeNull();
		expect(acpTranscript.goal(OTHER)).toEqual(stoppedGoal);
		const replay = update(goalUpdate);
		acpTranscript.applyFrame({ ...replay, connectionId: "01932d5e-0000-7000-8000-0000000000c2", generation: 2 });
		expect(acpTranscript.goal(SESSION)).toEqual(stoppedGoal);
		expect(acpTranscript.entries(SESSION)).toEqual([]);
	});
});

describe("acpTranscript: messages", () => {
	// Catches: an image-only prompt loses its user bubble. ego 0.4.x journals the
	// prompt's joined text (empty for images alone) and echoes only that text block
	// (ego-core public/mod.rs UserPrompt -> v2_projection UserMessage), never the image.
	it("shows a user row for an image-only prompt echoed by ego as empty text", () => {
		acpTranscript.applyFrame(frame({ kind: "promptSent", text: "Image" }));
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message", messageId: "m-img", content: [text("")] }));
		const users = acpTranscript.entries(SESSION).filter((entry) => entry.kind === "user");
		expect(users).toHaveLength(1);
		expect(users[0]).toMatchObject({ messageId: "m-img" });
	});

	// Catches: the reducer keeps only text blocks, so a pasted image vanishes from the
	// bubble; or a replayed echo of the same messageId adds a second bubble.
	it("keeps the image blocks of a user message and replaces them on replay", () => {
		const image = { type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" };
		const message = { sessionUpdate: "user_message", messageId: "m-pic", content: [image, text("dinner")] };
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message_chunk", content: text("before"), messageId: "m0" }));
		acpTranscript.applyFrame(update(message));
		acpTranscript.applyFrame(update(message));
		const users = acpTranscript.entries(SESSION).filter((entry) => entry.kind === "user");
		expect(users).toHaveLength(2);
		expect(users[1]).toMatchObject({
			messageId: "m-pic",
			text: "dinner",
			images: [{ mimeType: "image/png", data: "iVBORw0KGgo=" }],
		});
	});

	// Catches: steering creates an optimistic bubble or merges its echo into the preceding reply.
	it("shows mid-turn steering once at the echoed conversation position", () => {
		acpTranscript.applyFrame(frame({ kind: "promptSent", text: "desktop" }));
		acpTranscript.applyFrame(
			update({ sessionUpdate: "user_message_chunk", content: text("desktop"), messageId: "first" }),
		);
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message_chunk", content: text("working"), messageId: "reply" }),
		);
		acpTranscript.applyFrame(
			update({ sessionUpdate: "user_message_chunk", content: text("phone"), messageId: "steer" }),
		);
		expect(acpTranscript.entries(SESSION).map((entry) => entry.kind)).toEqual(["user", "agent", "user"]);
		expect(
			acpTranscript
				.entries(SESSION)
				.filter((entry) => entry.kind === "user")
				.map((entry) => entry.text),
		).toEqual(["desktop", "phone"]);
	});

	// The live journal records tool completion between queue admission and the echoed prompt.
	it("does not duplicate a queued prompt echoed after a tool update", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: "work", status: "in_progress" }));
		acpTranscript.applyFrame(frame({ kind: "promptSent", text: "Continue checking" }));
		expect(acpTranscript.entries(SESSION).some((entry) => entry.kind === "user")).toBe(false);
		acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: "work", status: "completed" }));
		acpTranscript.applyFrame(
			update({ sessionUpdate: "user_message", messageId: "queued", content: [text("Continue checking")] }),
		);
		expect(acpTranscript.entries(SESSION).filter((entry) => entry.kind === "user")).toEqual([
			expect.objectContaining({ text: "Continue checking", messageId: "queued" }),
		]);
	});

	// Catches collapsing two deliberate identical sends or duplicating a repeated update.
	it("uses message identity, not text, for accepted user messages", () => {
		for (const messageId of ["a", "b", "a"]) {
			acpTranscript.applyFrame(update({ sessionUpdate: "user_message", content: [text("same")], messageId }));
		}
		expect(acpTranscript.entries(SESSION).map((entry) => entry.messageId)).toEqual(["a", "b"]);
	});

	// A turn streams one chunk at a time. Kept apart they render as one bubble
	// per word; joined at render time the grouping is re-derived every frame.
	it("joins consecutive chunks of the same kind into one message", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("one ") }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("two") }));

		expect(acpTranscript.entries(SESSION)).toEqual([{ id: "e1", kind: "agent", text: "one two" }]);
	});

	// Thinking is not the answer. Merging the two would put reasoning into the
	// message a person quotes back.
	it("keeps thoughts apart from the answer", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_thought_chunk", content: text("hmm") }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("hello") }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_thought_chunk", content: text("more") }));

		expect(acpTranscript.entries(SESSION).map((e) => e.kind)).toEqual(["thought", "agent", "thought"]);
	});

	// An image or an embedded resource carries no text. Rendering its JSON
	// instead would put a wall of base64 in the conversation.
	it("ignores a content block that carries no text", () => {
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message_chunk", content: { type: "image", mimeType: "image/png", data: "AAAA" } }),
		);

		expect(acpTranscript.entries(SESSION)).toEqual([]);
	});

	it("files each session's conversation under its own id", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("here") }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("there") }, OTHER));

		expect(acpTranscript.entries(SESSION)).toHaveLength(1);
		expect(acpTranscript.entries(OTHER)).toHaveLength(1);
	});

	// A connection-level frame belongs to no conversation. Filing it under one
	// would need a session id this frame does not have.
	it("drops a frame that names no session", () => {
		acpTranscript.applyFrame(frame({ kind: "connectionState", state: "failed" }, null));

		expect(acpTranscript.entries(SESSION)).toEqual([]);
	});
});

describe("acpTranscript: tool calls", () => {
	// One call is one card. A second card per update would show a file being
	// read three times because it was reported pending, running and done.
	it("folds updates into the card the call opened", () => {
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "tool_call_update",
				toolCallId: "t1",
				title: "Read AGENTS.md",
				kind: "read",
				status: "pending",
			}),
		);
		acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed" }));

		const entries = acpTranscript.entries(SESSION);
		expect(entries).toHaveLength(1);
		expect(entries[0]).toMatchObject({ kind: "tool", call: { title: "Read AGENTS.md", status: "completed" } });
	});

	// An update names only what changed, so copying its absent fields over
	// would erase the title and the locations the first frame carried.
	it("keeps what an update did not mention", () => {
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "tool_call_update",
				toolCallId: "t1",
				title: "Edit src/main.rs",
				locations: [{ path: "src/main.rs", line: 4 }],
			}),
		);
		acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: "t1", status: "failed" }));

		expect(acpTranscript.entries(SESSION)[0]).toMatchObject({
			call: { title: "Edit src/main.rs", locations: [{ path: "src/main.rs", line: 4 }], status: "failed" },
		});
	});

	// A session attached mid-flight replays updates for calls that started
	// before this client was listening. Dropping them would leave the work
	// invisible; an untitled card at least says something ran.
	it("shows an update for a call it never saw open", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: "t9", status: "in_progress" }));

		expect(acpTranscript.entries(SESSION)[0]).toMatchObject({ kind: "tool", call: { toolCallId: "t9", title: "t9" } });
	});
});

describe("acpTranscript: the plan", () => {
	const plan = (planId: string, entries: unknown[]) =>
		update({ sessionUpdate: "plan_update", plan: { type: "items", planId, entries } });

	// The agent sends the whole plan every time and the client replaces its
	// copy. Appending would show every intermediate version of the list.
	it("replaces the plan rather than appending another one", () => {
		acpTranscript.applyFrame(plan("p1", [{ content: "one", priority: "high", status: "pending" }]));
		acpTranscript.applyFrame(
			plan("p1", [
				{ content: "one", priority: "high", status: "completed" },
				{ content: "two", priority: "low", status: "pending" },
			]),
		);

		const plans = acpTranscript.entries(SESSION).filter((e) => e.kind === "plan");
		expect(plans).toHaveLength(1);
		expect(plans[0]).toMatchObject({ entries: [{ status: "completed" }, { content: "two" }] });
	});

	// Catches: every planId collapsing into one entry, so a second plan overwrites the first.
	it("keeps one entry per planId and removes only the plan that plan_removed names", () => {
		acpTranscript.applyFrame(plan("p1", [{ content: "one", priority: "high", status: "pending" }]));
		acpTranscript.applyFrame(plan("p2", [{ content: "two", priority: "low", status: "pending" }]));
		expect(acpTranscript.entries(SESSION).filter((e) => e.kind === "plan")).toHaveLength(2);

		acpTranscript.applyFrame(update({ sessionUpdate: "plan_removed", planId: "p1" }));
		const plans = acpTranscript.entries(SESSION).filter((e) => e.kind === "plan");
		expect(plans).toHaveLength(1);
		expect(plans[0]).toMatchObject({ planId: "p2" });
	});
});

describe("acpTranscript: how a turn ended", () => {
	it("does not treat a previous answer as a reply to the next empty turn", () => {
		acpTranscript.applyFrame(frame({ kind: "promptSent", text: "first" }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("done") }));
		acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));
		acpTranscript.applyFrame(frame({ kind: "turnStarted" }));
		acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));
		expect(acpTranscript.entries(SESSION).at(-1)).toMatchObject({ kind: "settled", stopReason: "empty" });
	});

	// A finished answer needs no marker — the answer is the marker.
	it("says nothing when a turn ended normally", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("done") }));
		acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));

		expect(acpTranscript.entries(SESSION).map((e) => e.kind)).toEqual(["agent"]);
	});

	// Cancelled, refused or out of room all end the turn without answering, and
	// a transcript that just stops there reads as the agent falling silent.
	it("records a turn that ended without answering", () => {
		acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "cancelled", usage: null }));

		expect(acpTranscript.entries(SESSION)).toEqual([{ id: "e1", kind: "settled", stopReason: "cancelled" }]);
	});
});

describe("acpTranscript: a prompt sent into a running turn", () => {
	// Catches: a message ego did not take into the running turn vanishing
	// silently, or its refusal ending the turn the agent is still working on.
	// The message is ego's recorded answer (-32800) to a prompt sent into a
	// turn that was then cancelled (recording `viewed-repo`).
	it("shows a refused message and leaves the turn running", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message", messageId: "first", content: [text("first")] }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("1\n2") }));
		acpTranscript.applyFrame(frame({ kind: "promptSent", text: "second" }));
		acpTranscript.applyFrame(frame({ kind: "promptRefused", message: "Request cancelled", code: -32800 }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("\n3") }));

		expect(acpTranscript.entries(SESSION).map((entry) => entry.kind)).toEqual(["user", "agent", "failed", "agent"]);
		expect(acpTranscript.entries(SESSION)[2]).toMatchObject({
			message: "Request cancelled",
		});
	});
});

describe("acpTranscript: starting over", () => {
	// `session/load` replays the whole history. Without clearing, the replay
	// lands under what is already there and every message appears twice.
	it("drops one session's history and leaves the others", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("old") }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", content: text("kept") }, OTHER));
		acpTranscript.clear(SESSION);

		expect(acpTranscript.entries(SESSION)).toEqual([]);
		expect(acpTranscript.entries(OTHER)).toHaveLength(1);
	});

	// What a person typed shows immediately, before any frame comes back.
	it("holds the message the user sent", () => {
		acpTranscript.noteUserMessage(SESSION, "hello");

		expect(acpTranscript.entries(SESSION)).toEqual([{ id: "e1", kind: "user", text: "hello" }]);
	});
});

describe("acpTranscript: notice cards", () => {
	// Shaped as ego 0.4.21 sends it: a standard `notice`, action in `_meta`.
	const notice = (title: string, action?: unknown, inherited?: boolean) => ({
		sessionUpdate: "notice",
		severity: "warning",
		title,
		_meta: {
			"it.straus.ego/noticeId": `n-${title}`,
			...(action ? { "it.straus.ego/action": action } : {}),
			...(inherited ? { "it.straus.ego/inherited": true } : {}),
		},
	});

	// Catches: out-of-turn updates dropped, or a card glued onto the previous reply.
	it("folds a notice that arrives after the turn settled as its own entry, in arrival order", () => {
		acpTranscript.applyFrame(frame({ kind: "turnStarted" }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", messageId: "m1", content: text("Done.") }));
		acpTranscript.applyFrame(frame({ kind: "turnSettled", stopReason: "end_turn", usage: null }));
		acpTranscript.applyFrame(
			update(notice("Worker finished: RESULT", { kind: "open_result", path: "/w/results/worker.md" })),
		);
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message_chunk", messageId: "m2", content: text("Next turn.") }),
		);
		expect(acpTranscript.entries(SESSION)).toEqual([
			{ id: "e1", kind: "agent", text: "Done.", messageId: "m1" },
			{
				id: "e2",
				kind: "notice",
				text: "Worker finished: RESULT",
				action: { kind: "open_result", path: "/w/results/worker.md" },
				noticeId: "n-Worker finished: RESULT",
				severity: "warning",
			},
			{ id: "e3", kind: "agent", text: "Next turn.", messageId: "m2" },
		]);
	});

	// Catches: answer/approve payloads lost, or an unknown action producing a dead button.
	it("reads the answer and approve payloads and drops an action it does not know", () => {
		acpTranscript.applyFrame(update(notice("a", { kind: "answer", question_id: "q1" })));
		acpTranscript.applyFrame(update(notice("b", { kind: "approve", request_id: "r1" })));
		acpTranscript.applyFrame(update(notice("c", { kind: "teleport" })));
		acpTranscript.applyFrame(update(notice("d", { kind: "open_result" })));
		expect(acpTranscript.entries(SESSION).map((entry) => (entry.kind === "notice" ? entry.action : "x"))).toEqual([
			{ kind: "answer", questionId: "q1" },
			{ kind: "approve", requestId: "r1" },
			undefined,
			undefined,
		]);
	});

	// Catches: the durable replayed card dropped, so every notice vanishes after a reopen.
	// Shape recorded from ego 0.4.21 replaying a session with `cardReplay` declared.
	it("shows a replayed _it.straus.ego/card as the same card a live notice produces", () => {
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "_it.straus.ego/card",
				id: "cost-anomaly-1",
				text: "Cost anomaly for anthropic/claude-opus-5-5: no usable price is available.",
				severity: "warning",
				action: { kind: "open_result", path: "/w/results/worker.md" },
			}),
		);
		expect(acpTranscript.entries(SESSION)).toEqual([
			{
				id: "e1",
				kind: "notice",
				text: "Cost anomaly for anthropic/claude-opus-5-5: no usable price is available.",
				action: { kind: "open_result", path: "/w/results/worker.md" },
				noticeId: "cost-anomaly-1",
				severity: "warning",
			},
		]);
	});

	// Catches: the removed v1 carriers still read: a card-salience chunk or a
	// session_info_update notice must be ordinary text / no entry now.
	it("no longer reads the v1 salience chunk or the session_info_update notice", () => {
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "agent_message_chunk",
				messageId: "m1",
				content: text("plain"),
				_meta: { "it.straus.ego/salience": "card" },
			}),
		);
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "session_info_update",
				_meta: { "it.straus.ego/notice": { salience: "card", text: "old shape" } },
			}),
		);
		expect(acpTranscript.entries(SESSION)).toEqual([{ id: "e1", kind: "agent", text: "plain", messageId: "m1" }]);
	});

	// Catches: every session_info_update (title, retry status) rendered as a blank card.
	it("adds no entry for a title or a provider retry", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "session_info_update", title: "Renamed" }));
		acpTranscript.applyFrame(
			update({
				sessionUpdate: "session_info_update",
				_meta: { "it.straus.ego/providerRetry": { text: "Retrying", delayMs: 1000 } },
			}),
		);
		expect(acpTranscript.entries(SESSION)).toEqual([]);
		expect(acpTranscript.title(SESSION)).toBe("Renamed");
		expect(acpTranscript.retry(SESSION)?.text).toBe("Retrying");
	});
});

describe("acpTranscript: whole-message updates and compaction", () => {
	// Catches: the whole-message upsert appended after its own chunks, so every reply shows twice.
	// Order recorded from ego 0.4.21: chunks, then agent_message with the full content.
	it("replaces what the chunks of a message built when agent_message names the same id", () => {
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message_chunk", messageId: "m1", content: text("Hi! What") }),
		);
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message_chunk", messageId: "m1", content: text(" can I help you with?") }),
		);
		acpTranscript.applyFrame(
			update({ sessionUpdate: "agent_message", messageId: "m1", content: [text("Hi! What can I help you with?")] }),
		);
		expect(acpTranscript.entries(SESSION)).toEqual([
			{ id: "e1", kind: "agent", text: "Hi! What can I help you with?", messageId: "m1" },
		]);
	});

	// Catches: a replayed message with no chunks dropped, leaving a reopened tab empty.
	it("creates an entry for an agent_message and a user_message it has not seen", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message", messageId: "u1", content: [text("hi")] }));
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message", messageId: "a1", content: [text("hello")] }));
		expect(acpTranscript.entries(SESSION)).toMatchObject([
			{ kind: "user", text: "hi", messageId: "u1" },
			{ kind: "agent", text: "hello", messageId: "a1" },
		]);
	});

	// Catches: automatic compaction treated as a successor session, or announced once per update.
	it("announces a completed compaction once, in the same session", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "compaction_update", compactionId: "c1", status: "in_progress" }));
		acpTranscript.applyFrame(update({ sessionUpdate: "compaction_update", compactionId: "c1", status: "completed" }));
		acpTranscript.applyFrame(update({ sessionUpdate: "compaction_update", compactionId: "c1", status: "completed" }));
		expect(acpTranscript.entries(SESSION)).toEqual([
			{ id: "e1", kind: "notice", text: "Conversation compacted", noticeId: "compaction:c1", severity: "info" },
		]);
	});

	// Catches: a replay that fails before its marker shown as a complete history.
	it("marks a replay that ended without replay_complete as truncated", () => {
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message", messageId: "u1", content: [text("hi")] }));
		acpTranscript.noteTruncatedReplay(SESSION);
		expect(acpTranscript.entries(SESSION).at(-1)).toMatchObject({ kind: "notice" });

		acpTranscript.reset();
		acpTranscript.applyFrame(update({ sessionUpdate: "user_message", messageId: "u1", content: [text("hi")] }));
		acpTranscript.applyFrame(update({ sessionUpdate: "replay_complete" }));
		acpTranscript.noteTruncatedReplay(SESSION);
		expect(acpTranscript.entries(SESSION)).toHaveLength(1);
	});
});

// Catches: durable message IDs discarded or separate replies merged, making a mid-history fork target the tip.
it("keeps durable message IDs across chunks and separate replies", () => {
	for (const [messageId, body] of [
		["reply-one", "first "],
		["reply-one", "reply"],
		["reply-two", "second reply"],
	])
		acpTranscript.applyFrame(update({ sessionUpdate: "agent_message_chunk", messageId, content: text(body) }));
	expect(
		acpTranscript
			.entries(SESSION)
			.map((entry) => ({ messageId: entry.messageId, text: "text" in entry ? entry.text : "" })),
	).toEqual([
		{ messageId: "reply-one", text: "first reply" },
		{ messageId: "reply-two", text: "second reply" },
	]);
});

// Catches: replay origin discarded or inherited and local chunks glued into one reply.
it("keeps inherited replay separate from the child's own reply", () => {
	acpTranscript.applyFrame(
		update({
			sessionUpdate: "agent_message_chunk",
			messageId: "parent",
			content: text("Inherited"),
			_meta: { "it.straus.ego/inherited": true },
		}),
	);
	acpTranscript.applyFrame(
		update({ sessionUpdate: "agent_message_chunk", messageId: "child", content: text("Local") }),
	);
	expect(acpTranscript.entries(SESSION)).toEqual([
		expect.objectContaining({ kind: "agent", text: "Inherited", messageId: "parent", inherited: true }),
		expect.objectContaining({ kind: "agent", text: "Local", messageId: "child" }),
	]);
	expect(acpTranscript.entries(SESSION)[1].inherited).toBeUndefined();
});
