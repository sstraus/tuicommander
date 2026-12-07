import { beforeEach, expect, it } from "vitest";
import { TERMINAL_OUTPUT_BYTE_LIMIT } from "../../stores/acpTerminalOutput";
import { acpTranscript } from "../../stores/acpTranscript";
import type { AcpClientEvent, AcpStreamFrame } from "../../types/acp";

// The update shapes are the ones ego 0.4.21 sends on ACP v2, as its own tests
// pin them: crates/ego-acp/tests/it/v2_updates.rs
// (`an_edit_reports_the_changed_files_as_diff_changes`,
// `an_exec_is_a_terminal_with_output_chunks`).

const SESSION = "01932d5e-0000-7000-8000-0000000000aa";
const CALL = "01a19689-1bf0-7072-9288-09a374ab2a64";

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

function base64(text: string): string {
	return btoa(String.fromCharCode(...new TextEncoder().encode(text)));
}

function call() {
	const entry = acpTranscript.entries(SESSION).find((candidate) => candidate.kind === "tool");
	if (entry?.kind !== "tool") throw new Error("no tool call entry");
	return entry.call;
}

beforeEach(() => {
	sequence = 0;
	acpTranscript.reset();
});

it("keeps the changed files of a v2 edit on its tool call", () => {
	// catches: `diff.changes[]` dropped because only the v1 `path`/`newText` diff is known.
	acpTranscript.applyFrame(
		update({ sessionUpdate: "tool_call_update", toolCallId: CALL, title: "edit", kind: "edit" }),
	);
	acpTranscript.applyFrame(
		update({
			sessionUpdate: "tool_call_update",
			toolCallId: CALL,
			status: "completed",
			content: [{ type: "diff", changes: [{ operation: "modify", path: "/workspace/src/lib.rs" }] }],
		}),
	);
	expect(call().content).toEqual([{ type: "diff", changes: [{ operation: "modify", path: "/workspace/src/lib.rs" }] }]);
	expect(call().status).toBe("completed");
});

it("folds a terminal's command, output chunks and exit into one terminal", () => {
	// catches: exec output of a v2 terminal never reaching the transcript.
	acpTranscript.applyFrame(
		update({ sessionUpdate: "terminal_update", terminalId: CALL, command: "echo hi", cwd: "/workspace" }),
	);
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: "aGkK" }));
	acpTranscript.applyFrame(
		update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: base64("però\n") }),
	);
	expect(acpTranscript.terminals(SESSION)[CALL]).toEqual({
		command: "echo hi",
		cwd: "/workspace",
		output: "hi\nperò\n",
		truncated: false,
	});
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_update", terminalId: CALL, exitStatus: {} }));
	const terminal = acpTranscript.terminals(SESSION)[CALL];
	expect(terminal.exitStatus).toEqual({});
	// catches: an exit patch erasing the command and the output it does not name.
	expect(terminal.command).toBe("echo hi");
	expect(terminal.output).toBe("hi\nperò\n");
});

it("keeps only the newest bytes of a terminal, cut at a character boundary", () => {
	// catches: unbounded growth of one terminal, and a cut inside a multi-byte character.
	const line = "è".repeat(1000); // 2000 bytes
	const chunks = Math.ceil(TERMINAL_OUTPUT_BYTE_LIMIT / 2000) + 2;
	// One leading ASCII byte makes the cut fall inside a two-byte character.
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: base64("a") }));
	for (let index = 0; index < chunks; index += 1) {
		acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: base64(line) }));
	}
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: base64("END") }));
	const terminal = acpTranscript.terminals(SESSION)[CALL];
	const bytes = new TextEncoder().encode(terminal.output).length;
	expect(bytes).toBeLessThanOrEqual(TERMINAL_OUTPUT_BYTE_LIMIT);
	expect(bytes).toBeGreaterThan(TERMINAL_OUTPUT_BYTE_LIMIT - 4);
	expect(terminal.truncated).toBe(true);
	expect(terminal.output.endsWith("èEND")).toBe(true);
	expect(terminal.output).not.toContain("�");
	expect(terminal.output.startsWith("a")).toBe(false);
});

it("joins a 3-byte and a 4-byte character split across output chunks", () => {
	// catches: U+FFFD from a string used as the byte accumulator between chunks.
	const bytes = new TextEncoder().encode("€ 😀\n");
	const chunk = (from: number, to?: number) =>
		update({
			sessionUpdate: "terminal_output_chunk",
			terminalId: CALL,
			data: btoa(String.fromCharCode(...bytes.subarray(from, to))),
		});
	// "€" is bytes 0..3, "😀" is bytes 4..8: cut inside each.
	acpTranscript.applyFrame(chunk(0, 1));
	acpTranscript.applyFrame(chunk(1, 6));
	acpTranscript.applyFrame(chunk(6));
	expect(acpTranscript.terminals(SESSION)[CALL].output).toBe("€ 😀\n");
});

it("replaces the output with the snapshot a terminal_update carries", () => {
	// catches: an authoritative `output` snapshot appended to the chunks instead of replacing them.
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: base64("stale") }));
	acpTranscript.applyFrame(
		update({ sessionUpdate: "terminal_update", terminalId: CALL, output: { data: base64("fresh") } }),
	);
	expect(acpTranscript.terminals(SESSION)[CALL].output).toBe("fresh");
});

it("tracks capabilities.cancel and the paused and cancelled statuses of a tool call", () => {
	// catches: the cancel capability or a v2 status lost in the fold, so Stop never shows
	// or a cancelled exec keeps reading as running.
	acpTranscript.applyFrame(
		update({
			sessionUpdate: "tool_call_update",
			toolCallId: CALL,
			title: "exec",
			kind: "execute",
			status: "in_progress",
			content: [{ type: "terminal", terminalId: CALL }],
			capabilities: { cancel: {} },
		}),
	);
	expect(call().capabilities).toEqual({ cancel: {} });
	acpTranscript.applyFrame(update({ sessionUpdate: "tool_call_update", toolCallId: CALL, status: "paused" }));
	expect(call().status).toBe("paused");
	expect(call().capabilities).toEqual({ cancel: {} });
	acpTranscript.applyFrame(
		update({ sessionUpdate: "tool_call_update", toolCallId: CALL, status: "cancelled", capabilities: null }),
	);
	expect(call().status).toBe("cancelled");
	expect(call().capabilities).toBeNull();
	// catches: the end of the turn rewriting a cancelled call as completed.
	acpTranscript.applyFrame({
		...update({}),
		event: { kind: "turnSettled", stopReason: "end_turn", usage: null },
	} as AcpStreamFrame);
	expect(call().status).toBe("cancelled");
});

it("drops the terminals of a session with its transcript", () => {
	// catches: a replay after `clear` appending the same output a second time.
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: "aGkK" }));
	acpTranscript.clear(SESSION);
	acpTranscript.applyFrame(update({ sessionUpdate: "terminal_output_chunk", terminalId: CALL, data: "aGkK" }));
	expect(acpTranscript.terminals(SESSION)[CALL].output).toBe("hi\n");
});
