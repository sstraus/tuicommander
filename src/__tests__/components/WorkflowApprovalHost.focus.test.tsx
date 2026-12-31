// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../mocks/tauri";

const { sent, state } = vi.hoisted(() => ({
	sent: [] as string[],
	state: { approvals: [] as unknown[] },
}));

vi.mock("../../components/WorkflowDesigner/neutralClient", () => ({
	neutralClient: () => async (request: { action: string }) => {
		if (request.action !== "inspect") sent.push(request.action);
		return { snapshot: { sequence: 1 }, progress: { name: "Release", approvals: state.approvals } };
	},
}));
// The real store saves on a timer that outlives the test.
vi.mock("../../stores/activityStore", () => ({
	activityStore: { hydrate: async () => {}, getActive: () => [], addItem: () => {}, removeItem: () => {} },
}));

import { WorkflowApprovalHost } from "../../components/WorkflowDesigner/WorkflowApprovalHost";
import { useKeyboardRedirect } from "../../hooks/useKeyboardRedirect";
import { revealWaitingItem } from "../../hooks/useWaitingItems";
import { refreshWorkflowApproval, workflowApprovals } from "../../stores/workflowApprovals";
import { focusedTerminal, press } from "../helpers/focusedTerminal";

let terminal: ReturnType<typeof focusedTerminal>;

const approval = (operatorRequest: unknown = null) => ({
	key: { digest: "k" },
	operator_request: operatorRequest,
	question: { revision: 1, title: "Ship it?", deadline_ms: Date.now() + 600_000 },
});
const refresh = () => refreshWorkflowApproval("/repo", "run-1");

beforeEach(async () => {
	sent.length = 0;
	state.approvals = [];
	registerTauriCommand("load_repositories", () => ({}));
	terminal = focusedTerminal();
	render(() => {
		useKeyboardRedirect();
		return <WorkflowApprovalHost />;
	});
	press("l");
	expect(terminal.pty).toBe("l");
});

afterEach(async () => {
	state.approvals = [];
	await refresh();
	cleanup();
	// The editor reports its lost focus on a timer.
	await new Promise((done) => setTimeout(done, 20));
	terminal.remove();
	vi.restoreAllMocks();
});

// Catches: the terminal keeps the focus, so the typed line runs in the shell behind the dialog.
it("keeps typed keys and Tab inside the approval dialog", async () => {
	state.approvals = [approval()];
	await refresh();
	const dialog = await screen.findByRole("dialog", { name: "Workflow approval" });

	press("r", "m", "Enter");
	const stops: (string | null)[] = [];
	for (let i = 0; i < 4; i++) {
		press("Tab", "x");
		expect(dialog.contains(document.activeElement)).toBe(true);
		stops.push(document.activeElement?.textContent ?? null);
	}

	expect(stops).toEqual(["Later", "Decline", "Approve", "Later"]);
	expect(terminal.pty).toBe("l");
});

// Catches: after the dialog closes the focus is lost and the user must click the terminal again.
it("returns the focus to the terminal on close", async () => {
	state.approvals = [approval()];
	await refresh();
	await screen.findByRole("dialog", { name: "Workflow approval" });

	press("Escape");

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(document.activeElement).toBe(terminal.input);
	press("s");
	expect(terminal.pty).toBe("ls");
	expect(sent).toEqual([]);
});

// Catches: the dialog opens by itself on a button or the field, and the next key answers it
// or the dialog underneath; a refresh moves the focus while the user works in the dialog.
it("does not answer from keys typed while it opens", async () => {
	const underneath: string[] = [];
	const listener = (event: KeyboardEvent) => event.key === "Enter" && underneath.push(event.key);
	document.addEventListener("keydown", listener);
	try {
		state.approvals = [approval({ question: "Which branch?" })];
		await refresh();
		const dialog = await screen.findByRole("dialog", { name: "Workflow approval" });

		press("y", " ", "Enter");

		expect(sent).toEqual([]);
		expect(underneath).toEqual([]);
		expect(screen.getByRole("dialog", { name: "Workflow approval" })).toBe(dialog);
		expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Clarification" }).value).toBe("");

		const later = screen.getByRole("button", { name: "Later" });
		later.focus();
		await refresh();
		expect(document.activeElement).toBe(later);
	} finally {
		document.removeEventListener("keydown", listener);
	}
});

// Catches: the user opens the question to answer it and the typed clarification is lost.
it("puts the focus in the clarification field when the user opens the approval", async () => {
	state.approvals = [approval({ question: "Which branch?" })];
	await refresh();
	await screen.findByRole("dialog", { name: "Workflow approval" });
	press("Escape");
	expect(document.activeElement).toBe(terminal.input);

	workflowApprovals.open({ project: "/repo", run: "run-1" });

	const field = await screen.findByRole("textbox", { name: "Clarification" });
	await waitFor(() => expect(document.activeElement).toBe(field));
	expect(sent).toEqual([]);
});

// Catches: the row of a workflow question opens only the run, so the answer cannot be given after Later.
it("opens the approval again from its waiting row after Later", async () => {
	state.approvals = [approval()];
	await refresh();
	(await screen.findByRole("button", { name: "Later" })).click();
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(screen.queryByRole("button")).toBeNull();

	revealWaitingItem({
		id: "workflow:run-1",
		kind: "workflow",
		title: "Ship it?",
		detail: "",
		options: [],
		project: "/repo",
		planId: null,
		story: null,
		target: { type: "workflow", runId: "run-1" },
	});

	expect(await screen.findByRole("button", { name: "Approve" })).toBeTruthy();
});
