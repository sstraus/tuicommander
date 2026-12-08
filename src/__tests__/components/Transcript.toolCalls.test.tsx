// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import type { AcpTerminal, AcpToolCall } from "../../types/acp";

afterEach(() => {
	cleanup();
	vi.restoreAllMocks();
});

const CALL = "01a19689-1bf0-7072-9288-09a374ab2a64";

function view(
	call: Partial<AcpToolCall>,
	options: { terminals?: Record<string, AcpTerminal>; onCancelToolCall?: (toolCallId: string) => void } = {},
) {
	const rendered = render(() => (
		<Transcript
			entries={() => [{ id: "tool", kind: "tool", call: { toolCallId: CALL, title: "exec", ...call } }]}
			busy={() => true}
			emptyMessage=""
			observeToolDuration={false}
			terminal={(terminalId) => options.terminals?.[terminalId]}
			onCancelToolCall={options.onCancelToolCall}
		/>
	));
	for (const details of rendered.container.querySelectorAll("details")) details.open = true;
	return rendered;
}

it("renders the changed files of a v2 diff as a reviewable list", () => {
	// catches: a diff with `changes[]` and no `path`/`newText` rendered as an empty edit or dropped.
	const rendered = view({
		title: "edit",
		kind: "edit",
		status: "completed",
		content: [
			{
				type: "diff",
				changes: [
					{ operation: "modify", path: "/workspace/src/lib.rs" },
					{ operation: "add", path: "/workspace/src/new.rs" },
					{ operation: "move", oldPath: "/workspace/a.rs", path: "/workspace/b.rs" },
				],
			},
		],
	});
	const rows = [...rendered.getByRole("figure", { name: "Changed files" }).querySelectorAll("li")].map(
		(row) => row.textContent,
	);
	expect(rows).toEqual([
		"Modified/workspace/src/lib.rs",
		"Added/workspace/src/new.rs",
		"Moved/workspace/a.rs → /workspace/b.rs",
	]);
	expect(rendered.queryByLabelText("New text")).toBeNull();
});

it("renders a terminal's command, state and output without escape sequences", () => {
	// catches: terminal content shown as a bare id while its output exists, and raw ANSI in the output.
	const content = [{ type: "terminal" as const, terminalId: CALL }];
	const running = view(
		{ kind: "execute", status: "in_progress", content },
		{ terminals: { [CALL]: { command: "cargo test", output: "\u001b[32mok\u001b[0m\n", truncated: true } } },
	);
	const terminal = running.getByRole("figure", { name: "Terminal: cargo test" });
	expect(running.getByRole("region", { name: "Terminal output" }).textContent).toBe("ok\n");
	expect(terminal.textContent).toContain("Running");
	expect(terminal.textContent).toContain("Earlier output is not shown.");
	cleanup();
	const exited = view(
		{ kind: "execute", status: "completed", content },
		{ terminals: { [CALL]: { command: "false", output: "", truncated: false, exitStatus: { exitCode: 1 } } } },
	);
	expect(exited.getByRole("figure", { name: "Terminal: false" }).textContent).toContain("Exited 1");
});

it("offers Stop only for a running call that advertised capabilities.cancel", () => {
	// catches: tool_call/cancel sent for a call the agent did not allow to be cancelled,
	// or for a call that is already final.
	const onCancelToolCall = vi.fn();
	const stop = () => view(current, { onCancelToolCall }).queryByRole("button", { name: "Stop tool call: exec" });
	let current: Partial<AcpToolCall> = { status: "in_progress" };
	expect(stop()).toBeNull();
	cleanup();
	current = { status: "in_progress", capabilities: { cancel: null } };
	expect(stop()).toBeNull();
	cleanup();
	current = { status: "cancelled", capabilities: { cancel: {} } };
	expect(stop()).toBeNull();
	cleanup();
	current = { status: "in_progress", capabilities: { cancel: {} } };
	const button = stop();
	if (!button) throw new Error("Stop is missing for a cancellable running call");
	const disclosure = button.closest("details");
	fireEvent.click(button);
	expect(onCancelToolCall).toHaveBeenCalledExactlyOnceWith(CALL);
	// catches: Stop also toggling the disclosure it sits in.
	expect(disclosure?.open).toBe(true);
});

it("names the paused and cancelled statuses instead of showing them as running", () => {
	// catches: a v2 status this client did not know falling back to "Running".
	const paused = view({ kind: "execute", status: "paused" });
	expect(paused.container.textContent).toContain("execute · Paused");
	cleanup();
	const cancelled = view({ kind: "execute", status: "cancelled" });
	expect(cancelled.container.textContent).toContain("execute · Cancelled");
	expect(cancelled.container.textContent).not.toContain("Running");
});

it("renders the patch text of a v2 diff under its changed files", () => {
	// catches: `patch.text` ignored, so an agent that sends hunks shows only file names.
	// jsdom has no canvas; the diff viewer measures its line-number column with one.
	vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
		font: "",
		measureText: () => ({ width: 8 }),
	} as unknown as CanvasRenderingContext2D);
	const patch = [
		"diff --git a/src/lib.rs b/src/lib.rs",
		"--- a/src/lib.rs",
		"+++ b/src/lib.rs",
		"@@ -1,2 +1,2 @@",
		" fn main() {",
		"-    old_call();",
		"+    new_call();",
		"",
	].join("\n");
	const rendered = view({
		kind: "edit",
		status: "completed",
		content: [
			{
				type: "diff",
				changes: [{ operation: "modify", path: "/workspace/src/lib.rs" }],
				patch: { format: "git_patch", text: patch },
			},
		],
	});
	const region = rendered.getByRole("region", { name: "Patch: src/lib.rs" });
	expect(region.textContent).toContain("new_call();");
	expect(region.textContent).toContain("old_call();");
});
