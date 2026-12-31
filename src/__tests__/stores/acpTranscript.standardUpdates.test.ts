import { beforeEach, describe, expect, it } from "vitest";

import { acpTranscript } from "../../stores/acpTranscript";
import type { AcpClientEvent, AcpStreamFrame } from "../../types/acp";

// Update shapes are the ones ego 0.4.21 projects on ACP v2
// (`crates/ego-acp/tests/it/v2_updates.rs` and `v2_resume.rs` in ego).

const SESSION = "01932d5e-0000-7000-8000-0000000000aa";

let sequence = 0;

function update(body: Record<string, unknown>): AcpStreamFrame {
	sequence += 1;
	return {
		kind: "event",
		connectionId: "01932d5e-0000-7000-8000-0000000000c1",
		generation: 1,
		sequence,
		sessionId: SESSION,
		turnId: null,
		event: { kind: "sessionUpdate", update: body } as unknown as AcpClientEvent,
	};
}

function apply(...bodies: Record<string, unknown>[]): void {
	for (const body of bodies) acpTranscript.applyFrame(update(body));
}

const entries = () => acpTranscript.entries(SESSION);
const text = (body: string) => ({ type: "text", text: body });

beforeEach(() => {
	sequence = 0;
	acpTranscript.reset();
});

describe("acpTranscript: standard notice", () => {
	const notice = {
		sessionUpdate: "notice",
		severity: "info",
		title: "Worker finished: RESULT",
		_meta: {
			"it.straus.ego/noticeId": "card-7",
			"it.straus.ego/action": { kind: "open_result", path: "/workspace/results/worker.md" },
		},
	};

	// catches: a v2 notice dropped because only `session_info_update` metadata is read.
	it("shows a notice as a card with the action from _meta", () => {
		apply(notice);
		expect(entries()).toMatchObject([
			{
				kind: "notice",
				text: "Worker finished: RESULT",
				severity: "info",
				action: { kind: "open_result", path: "/workspace/results/worker.md" },
			},
		]);
	});

	// catches: a notice with no ego metadata (another agent, a hook error) needing an action to render.
	it("shows a notice without _meta, with its description under the title", () => {
		apply({ sessionUpdate: "notice", severity: "error", title: "The hook failed", description: "exit 2" });
		expect(entries()).toMatchObject([{ kind: "notice", text: "The hook failed\n\nexit 2", severity: "error" }]);
		expect(entries()[0]).toHaveProperty("action", undefined);
	});

	// catches: the same card shown twice when ego repeats it under one notice id.
	it("shows one card per notice id", () => {
		apply(notice, notice);
		expect(entries()).toHaveLength(1);
	});

	// catches: a replayed durable card dropped as an unknown update, so a reopened chat loses its failure card.
	it("shows a replayed durable card, marked inherited when ego says so", () => {
		apply(
			{
				sessionUpdate: "_it.straus.ego/card",
				id: "card-1",
				text: "the disk exploded",
				severity: "error",
				action: null,
			},
			{
				sessionUpdate: "_it.straus.ego/card",
				id: "card-2",
				text: "Results are ready",
				severity: "info",
				action: { kind: "answer", question_id: "q-1" },
				_meta: { "it.straus.ego/inherited": true },
			},
		);
		expect(entries()).toMatchObject([
			{ kind: "notice", text: "the disk exploded", severity: "error" },
			{
				kind: "notice",
				text: "Results are ready",
				action: { kind: "answer", questionId: "q-1" },
				inherited: true,
			},
		]);
	});

	// catches: a live notice and its replayed card both shown after a reconnect that kept the transcript.
	it("does not repeat a live notice when its card is replayed", () => {
		apply(notice, {
			sessionUpdate: "_it.straus.ego/card",
			id: "card-7",
			text: "Worker finished: RESULT",
			severity: "info",
			action: null,
		});
		expect(entries()).toHaveLength(1);
	});
});

describe("acpTranscript: plans by id", () => {
	const plan = (planId: string, ...contents: string[]) => ({
		sessionUpdate: "plan_update",
		plan: {
			type: "items",
			planId,
			entries: contents.map((content) => ({ content, priority: "medium", status: "pending" })),
		},
	});
	const plans = () => entries().filter((entry) => entry.kind === "plan");

	// catches: `plan_update` ignored because only v1 `plan` is read, or its entries read from the top level.
	it("shows a plan_update and replaces it by plan id", () => {
		apply(plan("worklist", "a"), plan("worklist", "a", "b"));
		expect(plans()).toMatchObject([{ planId: "worklist", entries: [{ content: "a" }, { content: "b" }] }]);
	});

	// catches: one plan overwriting another because the plan id is not the key.
	it("keeps two plan ids apart and removes only the named one", () => {
		apply(plan("worklist", "a"), plan("review", "r"), { sessionUpdate: "plan_removed", planId: "worklist" });
		expect(plans()).toMatchObject([{ planId: "review", entries: [{ content: "r" }] }]);
	});

	// catches: a removal for an unknown id removing another plan.
	it("ignores a removal for a plan id it does not hold", () => {
		apply(plan("worklist", "a"), { sessionUpdate: "plan_removed", planId: "other" });
		expect(plans()).toHaveLength(1);
	});

	// catches: stale steps left on screen after the plan was replaced by content this client cannot draw.
	it("drops the steps of a plan replaced by a content type it cannot draw", () => {
		apply(plan("worklist", "a"), {
			sessionUpdate: "plan_update",
			plan: { type: "markdown", planId: "worklist", content: "# Plan" },
		});
		expect(plans()).toMatchObject([{ planId: "worklist", entries: [] }]);
	});
});

describe("acpTranscript: compaction in the same session", () => {
	// catches: a compaction that leaves no trace, or one card per status update.
	it("shows one card per compaction and updates it in place", () => {
		apply({ sessionUpdate: "agent_message_chunk", content: text("before"), messageId: "m-1" });
		apply({ sessionUpdate: "compaction_update", compactionId: "c-1", status: "in_progress" });
		expect(entries().at(-1)).toMatchObject({ kind: "notice", text: "Compacting the conversation…" });
		apply({ sessionUpdate: "compaction_update", compactionId: "c-1", status: "completed" });
		expect(entries()).toMatchObject([
			{ kind: "agent", text: "before" },
			{ kind: "notice", text: "Conversation compacted", severity: "info" },
		]);
	});

	// catches: a failed compaction reported as done, or its diagnostic lost.
	it("shows why a compaction failed", () => {
		apply({
			sessionUpdate: "compaction_update",
			compactionId: "c-2",
			status: "failed",
			error: "nothing was published",
		});
		expect(entries()).toMatchObject([
			{ kind: "notice", text: "Compaction failed: nothing was published", severity: "error" },
		]);
	});

	// catches: a patch without a status resetting the card to "in progress".
	it("keeps the status when an update omits it", () => {
		apply(
			{ sessionUpdate: "compaction_update", compactionId: "c-3", status: "completed" },
			{ sessionUpdate: "compaction_update", compactionId: "c-3", summary: [text("summary")] },
		);
		expect(entries()).toMatchObject([{ kind: "notice", text: "Conversation compacted" }]);
	});
});

describe("acpTranscript: the end of a compaction turn", () => {
	// The frames of a `/compact` on codex-acp 2.16.1.
	const turn = (prompt: string, status: string) => {
		const at = (event: unknown) => acpTranscript.applyFrame({ ...update({}), event } as AcpStreamFrame);
		at({ kind: "turnStarted" });
		apply(
			{ sessionUpdate: "user_message_chunk", messageId: `p-${prompt}`, content: text(prompt) },
			{ sessionUpdate: "compaction_update", compactionId: `c-${prompt}`, status: "in_progress" },
			{ sessionUpdate: "compaction_update", compactionId: `c-${prompt}`, status },
		);
		at({ kind: "turnSettled", stopReason: "end_turn", usage: null });
		return entries()
			.slice(1)
			.map((entry) =>
				entry.kind === "settled" ? entry.stopReason : entry.kind === "notice" ? entry.text : entry.kind,
			);
	};

	// catches: a success that reads like a failure, and a real silence that is hidden with it.
	it.each([
		["/compact", "completed", ["Conversation compacted"]],
		["/compact keep the plan", "completed", ["Conversation compacted"]],
		["/compact", "failed", ["Compaction failed", "empty"]],
		["Plan the release", "completed", ["Conversation compacted", "empty"]],
	])("%s, %s", (prompt, status, shown) => {
		expect(turn(prompt, status)).toEqual(shown);
	});
});

describe("acpTranscript: agent_message upsert", () => {
	const agents = () => entries().filter((entry) => entry.kind === "agent");

	// catches: the whole-message update appended after the chunks, so the reply shows twice.
	it("replaces what the chunks of that message accumulated", () => {
		apply(
			{ sessionUpdate: "agent_message_chunk", content: text("Hel"), messageId: "m-1" },
			{ sessionUpdate: "agent_message_chunk", content: text("lo"), messageId: "m-1" },
			{ sessionUpdate: "agent_message", messageId: "m-1", content: [text("Hello.")] },
		);
		expect(agents()).toMatchObject([{ text: "Hello.", messageId: "m-1" }]);
	});

	// catches: a reply that was never chunked (no streaming) not shown at all.
	it("shows a message that arrives whole", () => {
		apply({ sessionUpdate: "agent_message", messageId: "m-2", content: [text("Whole "), text("reply")] });
		expect(agents()).toMatchObject([{ text: "Whole reply", messageId: "m-2" }]);
		acpTranscript.applyFrame({
			...update({}),
			event: { kind: "turnSettled", stopReason: "end_turn" },
		} as AcpStreamFrame);
		expect(entries().some((entry) => entry.kind === "settled")).toBe(false);
	});

	// catches: a replay primer (`content: []`) leaving the old text, so replayed chunks double the message.
	it("empties a message on an empty content, and later chunks rebuild it", () => {
		apply(
			{ sessionUpdate: "agent_message_chunk", content: text("stale"), messageId: "m-3" },
			{ sessionUpdate: "tool_call_update", toolCallId: "t-1", title: "Read" },
			{ sessionUpdate: "agent_message", messageId: "m-3", content: [] },
			{ sessionUpdate: "agent_message_chunk", content: text("fresh"), messageId: "m-3" },
		);
		expect(agents()).toMatchObject([{ text: "fresh", messageId: "m-3" }]);
	});

	// catches: an update that only patches `_meta` erasing the message text.
	it("leaves the text alone when content is omitted", () => {
		apply(
			{ sessionUpdate: "agent_message_chunk", content: text("kept"), messageId: "m-4" },
			{ sessionUpdate: "agent_message", messageId: "m-4" },
		);
		expect(agents()).toMatchObject([{ text: "kept" }]);
	});

	// catches: an upsert for one message rewriting another reply.
	it("touches only the message it names", () => {
		apply(
			{ sessionUpdate: "agent_message_chunk", content: text("first"), messageId: "m-5" },
			{ sessionUpdate: "tool_call_update", toolCallId: "t-2", title: "Read" },
			{ sessionUpdate: "agent_message_chunk", content: text("second"), messageId: "m-6" },
			{ sessionUpdate: "agent_message", messageId: "m-6", content: [text("second, final")] },
		);
		expect(agents()).toMatchObject([{ text: "first" }, { text: "second, final" }]);
	});
});
