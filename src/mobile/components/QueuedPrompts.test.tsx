import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import type { QueuedCommand } from "../../hooks/usePty";
import { setRemoteBaseUrlLookup, setSessionConnectionLookup } from "../../transportRuntime";
import { QueuedPrompts } from "./QueuedPrompts";

const sessionId = "busy-owner";
const queueUrl = `https://owner.invalid/sessions/${sessionId}/queue`;
const ownerA = { id: 41, text: "owner A", kind: "user_command", send_now: "interrupt" } satisfies QueuedCommand;
const ownerB = { ...ownerA, id: 42, text: "owner B" };
const refusal = "Steer refused (idle_timeout). The prompt stays queued.";

function fixture(entries: QueuedCommand[], reject = false) {
	let queue = entries;
	const mutations: [string, string][] = [];
	setSessionConnectionLookup((id) => (id === sessionId ? "owner-host" : undefined));
	setRemoteBaseUrlLookup((id) => (id === "owner-host" ? "https://owner.invalid" : undefined));
	vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
		const method = init?.method ?? "GET";
		if (method === "GET" && input === queueUrl) return Response.json(queue);
		mutations.push([method, input]);
		if (method === "POST" && input === `${queueUrl}/42/send-now`) {
			if (reject) return Response.json({ error: refusal }, { status: 409 });
			queue = queue.filter(({ id }) => id !== 42);
			return Response.json(true);
		}
		return Response.json({ error: "Unexpected request" }, { status: 500 });
	});
	const [canSteer, setCanSteer] = createSignal(true);
	// Keep the test replayable on the existing pre-fix row boundary.
	const steering = {
		get canSteer() {
			return canSteer();
		},
	};
	const view = render(() => <QueuedPrompts sessionId={sessionId} count={entries.length} revision={0} {...steering} />);
	return { ...view, mutations, setCanSteer };
}

afterEach(() => {
	cleanup();
	vi.unstubAllGlobals();
	setSessionConnectionLookup(() => undefined);
	setRemoteBaseUrlLookup(() => undefined);
});

// Catches a missing row action, or steering the FIFO head instead of the selected owner prompt.
it("steers only owner B on the owning host and leaves owner A queued", async () => {
	const view = fixture([ownerA, ownerB]);
	await view.findByRole("button", { name: "Cancel queued prompt owner B" });
	const steerB = view.queryByRole("button", { name: "Steer queued prompt owner B" });
	expect(steerB).not.toBeNull();
	fireEvent.click(steerB!);
	await waitFor(() => expect(view.queryByText("owner B")).toBeNull());
	expect(view.getByText("owner A")).toBeDefined();
	expect(view.mutations).toEqual([["POST", "https://owner.invalid/sessions/busy-owner/queue/42/send-now"]]);
});

// Catches an optimistic deletion or a hidden refusal on the selected row.
it("shows a rejected steer and keeps owner B queued", async () => {
	const view = fixture([ownerA, ownerB], true);
	fireEvent.click(await view.findByRole("button", { name: "Steer queued prompt owner B" }));
	expect((await view.findByRole("alert")).textContent).toContain(refusal);
	await waitFor(() =>
		expect(view.getByRole<HTMLButtonElement>("button", { name: "Steer queued prompt owner B" }).disabled).toBe(false),
	);
	expect(view.getByText("owner A")).toBeDefined();
	expect(view.getByText("owner B")).toBeDefined();
	expect(view.mutations).toEqual([["POST", `${queueUrl}/42/send-now`]]);
});

// Catches showing Steer from an absent/unknown capability, on a held row, or after the CLI gate closes.
it("withholds steering independently of Cancel and Clear all", async () => {
	const view = fixture([
		ownerA,
		{ ...ownerB, send_now: undefined },
		{ ...ownerA, id: 43, text: "held", held_reason: "codex_verified_thread_unavailable" },
		{ ...ownerA, id: 44, text: "unsupported", send_now: "unknown" as QueuedCommand["send_now"] },
	]);
	await view.findByText("unsupported");
	expect(
		view.getAllByRole("button", { name: /^Steer queued prompt/ }).map((button) => button.getAttribute("aria-label")),
	).toEqual(["Steer queued prompt owner A"]);
	view.setCanSteer(false);
	expect(view.queryAllByRole("button", { name: /^Steer queued prompt/ })).toHaveLength(0);
	expect(view.getAllByRole("button", { name: /^Cancel queued prompt/ })).toHaveLength(4);
	expect(view.getByRole("button", { name: "Clear all" })).toBeDefined();
	expect(view.mutations).toEqual([]);
});
