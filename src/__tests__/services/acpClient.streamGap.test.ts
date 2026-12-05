import { beforeEach, describe, expect, it, vi } from "vitest";

// The IPC boundary and the frame transport are the two edges of this module.
// Both are replaced here because what is under test is neither of them: it is
// what the client does with a cursor, a gap and a dropped socket.
vi.mock("../../invoke", () => ({ invoke: vi.fn() }));

import { invoke } from "../../invoke";
import { createAcpClient } from "../../services/acpClient";
import { acpStore } from "../../stores/acp";
import { acpTranscript } from "../../stores/acpTranscript";
import type { AcpConnectionSnapshot } from "../../types/acp";
import { answering, CONNECTION, FakeStreams, frame, GAP, ROOT, SESSION, snapshot } from "./acpClientFixtures";

const mockInvoke = invoke as unknown as ReturnType<typeof vi.fn>;

let streams: FakeStreams;
let client: ReturnType<typeof createAcpClient>;

beforeEach(() => {
	mockInvoke.mockReset();
	mockInvoke.mockImplementation(answering());
	acpStore.reset();
	acpTranscript.reset();
	streams = new FakeStreams();
	client = createAcpClient(streams.open);
});

describe("acpClient: a stream that falls behind the journal", () => {
	// Catches: a resume cursor below the retained floor leaving the client
	// without a live subscription. Asking for the lost cursor again gets the same
	// gap, so the client reloads the snapshot and reads from what the journal
	// still holds, without a person pressing Recover.
	it("after a gap reloads the snapshot and keeps reading live from the journal floor", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		mockInvoke.mockClear();
		streams.deliver(GAP);
		streams.drop();
		await vi.waitFor(() => expect(acpStore.isStreaming(CONNECTION)).toBe(true));

		expect(mockInvoke).toHaveBeenCalledWith("acp_connection_snapshot", { connectionId: CONNECTION });
		expect(mockInvoke).toHaveBeenCalledWith("acp_pending_interactions", { connectionId: CONNECTION });
		expect(streams.opened).toHaveLength(2);
		expect(streams.last.afterSequence).toBe(0);
		expect(acpStore.gap(CONNECTION)).toBeNull();
		const chunk = {
			...frame(40),
			event: {
				kind: "sessionUpdate",
				update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "still here" } },
			},
		} as const;
		streams.deliver(chunk);
		expect(acpTranscript.entries(SESSION)).toContainEqual(
			expect.objectContaining({ kind: "agent", text: "still here" }),
		);
	});

	// Catches: the resync skipping past the lost events in silence, so the
	// conversation reads as whole while part of it never reached this window.
	it("marks the hole in each conversation the connection holds", async () => {
		const attached = snapshot({
			attachments: [
				{
					sessionId: SESSION,
					state: "idle",
					cwd: ROOT,
					additionalDirectories: [],
					configOptions: [],
					usage: null,
					activeTurn: null,
					queuedPrompts: [],
					pendingPermissionIds: [],
					pendingElicitationIds: [],
				},
			],
		});
		mockInvoke.mockImplementation(answering({ acp_connect: attached, acp_connection_snapshot: attached }));
		await client.connect(ROOT);
		streams.deliver({
			...frame(2),
			event: {
				kind: "sessionUpdate",
				update: {
					sessionUpdate: "user_message",
					messageId: "before",
					content: [{ type: "text", text: "before" }],
				} as never,
			},
		});
		streams.deliver(GAP);
		await vi.waitFor(() => expect(acpStore.isStreaming(CONNECTION)).toBe(true));

		expect(acpTranscript.entries(SESSION).map((entry) => entry.kind)).toEqual(["user", "notice"]);
	});

	// Catches: a resynced stream that drops before its first frame resuming from
	// the lost cursor, which gaps again and turns every socket drop into another
	// snapshot reload.
	it("resumes a resynced stream from the floor until a frame moves the cursor", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		streams.deliver(GAP);
		await vi.waitFor(() => expect(streams.opened).toHaveLength(2));
		streams.drop();
		await vi.waitFor(() => expect(streams.opened).toHaveLength(3));

		expect(streams.last.afterSequence).toBe(0);
	});

	// Catches: an endless reload loop when the stream gaps again before it
	// delivered anything from the floor, which only a vanished journal does.
	it("does not resync a stream that gapped again before its first frame", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		streams.deliver(GAP);
		await vi.waitFor(() => expect(streams.opened).toHaveLength(2));
		streams.deliver(GAP);
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(streams.opened).toHaveLength(2);
		expect(acpStore.gap(CONNECTION)?.code).toBe("stream_gap");
	});

	// Catches: a connection the host no longer has spinning on resync. The gap
	// stays on screen with its Recover button, which is the one recovery left.
	it("keeps the gap when the snapshot cannot be reloaded", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		mockInvoke.mockImplementation((command: string) =>
			command === "acp_connection_snapshot"
				? Promise.reject({ code: "not_found", message: "gone" })
				: answering()(command),
		);
		streams.deliver(GAP);
		streams.drop();
		await vi.waitFor(() =>
			expect(mockInvoke).toHaveBeenCalledWith("acp_connection_snapshot", { connectionId: CONNECTION }),
		);
		await Promise.resolve();

		expect(streams.opened).toHaveLength(1);
		expect(acpStore.gap(CONNECTION)?.code).toBe("stream_gap");
		expect(acpStore.isStreaming(CONNECTION)).toBe(false);
	});

	/** A snapshot reload the test settles by hand, so a disconnect can land while it is in flight. */
	function holdSnapshotReload() {
		const held: { release: (value: AcpConnectionSnapshot) => void } = { release: () => undefined };
		mockInvoke.mockImplementation((command: string) =>
			command === "acp_connection_snapshot"
				? new Promise<AcpConnectionSnapshot>((resolve) => {
						held.release = resolve;
					})
				: answering()(command),
		);
		return held;
	}

	// Catches: a resync that finishes after the person closed the chat and opens
	// a stream (and re-creates the store entry) for a connection that is gone.
	it("does not reopen a connection that was disconnected while the snapshot reloaded", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		const held = holdSnapshotReload();
		streams.deliver(GAP);
		await vi.waitFor(() =>
			expect(mockInvoke).toHaveBeenCalledWith("acp_connection_snapshot", { connectionId: CONNECTION }),
		);
		mockInvoke.mockImplementation(answering());
		await client.disconnect(CONNECTION);
		held.release(snapshot());
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(streams.opened).toHaveLength(1);
		expect(acpStore.connection(CONNECTION)).toBeNull();
	});

	// Catches: a resync that finishes after the connection was adopted again and
	// opens a third stream beside the live one, so every frame is read twice.
	it("does not open a second stream when the connection was adopted again during the reload", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		const held = holdSnapshotReload();
		streams.deliver(GAP);
		await vi.waitFor(() =>
			expect(mockInvoke).toHaveBeenCalledWith("acp_connection_snapshot", { connectionId: CONNECTION }),
		);
		mockInvoke.mockImplementation(answering());
		await client.connect(ROOT);
		const opened = streams.opened.length;
		held.release(snapshot());
		await new Promise((resolve) => setTimeout(resolve, 0));

		expect(streams.opened).toHaveLength(opened);
	});

	// Catches: the floor flag outliving the first frame, so a second gap on a
	// long-lived chat is treated as "the floor itself gapped" and the chat stops
	// receiving again, which is the original defect.
	it("resyncs again when a stream that already delivered from the floor gaps a second time", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		streams.deliver(GAP);
		await vi.waitFor(() => expect(streams.opened).toHaveLength(2));
		streams.deliver(frame(40));
		streams.deliver(GAP);
		await vi.waitFor(() => expect(streams.opened).toHaveLength(3));
		await vi.waitFor(() => expect(acpStore.isStreaming(CONNECTION)).toBe(true));

		expect(streams.last.afterSequence).toBe(0);
		expect(acpStore.gap(CONNECTION)).toBeNull();
	});

	// Catches: a reopen that fails once after a gap going back to the lost
	// cursor, which gaps again and leaves the chat stopped.
	it("keeps reading from the floor when the reopen after a gap fails once", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		streams.failOpens(1);
		streams.deliver(GAP);
		await vi.waitFor(() => expect(streams.opened).toHaveLength(3));
		await vi.waitFor(() => expect(acpStore.isStreaming(CONNECTION)).toBe(true));

		expect(streams.opened.slice(1).map((options) => options.afterSequence)).toEqual([0, 0]);
	});

	// Catches: a resync that reloads the open questions but never applies them,
	// so a permission raised inside the hole is invisible and the session looks
	// idle while the agent waits on it.
	it("shows a question that was raised inside the hole", async () => {
		await client.connect(ROOT);
		streams.deliver(frame(2));
		mockInvoke.mockImplementation(
			answering({
				acp_pending_interactions: [
					{
						kind: "permission",
						requestId: "req-hole",
						sessionId: SESSION,
						request: { sessionId: SESSION, title: "Permission", options: [] },
					},
				],
			}),
		);
		streams.deliver(GAP);
		await vi.waitFor(() => expect(acpStore.isStreaming(CONNECTION)).toBe(true));

		expect(acpStore.interactions(CONNECTION).map((i) => i.requestId)).toEqual(["req-hole"]);
	});
});
