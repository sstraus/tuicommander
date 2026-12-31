// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { CommandInput } from "../../mobile/components/CommandInput";
import { TerminalKeybar } from "../../mobile/components/TerminalKeybar";
import { closeTerminalPromptDraft } from "../../stores/terminalPromptDraft";

// Real composer and HTTP mapper; the host boundary records wire operations.
const sessions = new Set<string>();
afterEach(async () => {
	vi.useRealTimers();
	cleanup();
	for (const session of sessions) await closeTerminalPromptDraft(session);
	sessions.clear();
	await new Promise((resolve) => setTimeout(resolve, 150));
	vi.unstubAllGlobals();
	localStorage.clear();
});
function recordingHttpHost() {
	vi.stubGlobal("__TAURI_SHIM__", true);
	const requests: { path: string; body: Record<string, unknown> }[] = [];
	const snapshots: string[] = [];
	const receipts = new Map<string, Record<string, unknown>>();
	const host = {
		cut: false,
		inputLine: "",
		revision: 0,
		known: true,
		latency: 0,
		writeReply: null as Promise<void> | null,
	};
	vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
		const path = new URL(url, "http://localhost").pathname;
		if (init?.method !== "POST" || !path.startsWith("/sessions/")) return new Response("[]");
		const body = JSON.parse(String(init.body));
		const snapshot = () => ({ text: host.inputLine, revision: host.revision, known: host.known });
		let response: Record<string, unknown> = { accepted: true, typed: true, submitted: true, acknowledged: true };
		let status = 200;
		if (body.composer_action === "snapshot") {
			snapshots.push(path);
			response = { accepted: true, composer: snapshot() };
		} else {
			requests.push({ path, body });
			if (body.idempotency_key && receipts.has(body.idempotency_key)) {
				response = receipts.get(body.idempotency_key)!;
			} else if (body.composer_action) {
				if (!host.known || body.expected_revision !== host.revision) {
					status = 409;
					response = {
						submitted: false,
						reason: host.known ? "composer_changed" : "composer_unknown",
						composer: snapshot(),
					};
				} else {
					host.inputLine = body.composer_action === "replace" ? body.input : "";
					host.revision += body.composer_action === "replace" ? 2 : 1;
					response.composer = snapshot();
					if (body.composer_action === "reply") delete response.accepted;
				}
			} else if (body.data) {
				host.revision++;
				if (/[\t\x10\x0e\x12]|\x1b\[[AB]/.test(String(body.data))) host.known = false;
			}
			if (body.idempotency_key && status === 200) receipts.set(body.idempotency_key, response);
			if (host.writeReply) await host.writeReply;
			if (host.cut)
				return new Promise<Response>((_resolve, reject) => {
					const fail = () => reject(new DOMException("Timed out", "AbortError"));
					if (init.signal?.aborted) fail();
					else init.signal?.addEventListener("abort", fail);
				});
		}
		if (host.latency) await new Promise((resolve) => setTimeout(resolve, host.latency));
		return new Response(JSON.stringify(response), { status, headers: { "content-type": "application/json" } });
	});
	return { requests, snapshots, host };
}
function mountComposer(sid: string, props: Partial<Parameters<typeof CommandInput>[0]> = {}) {
	sessions.add(sid);
	let insert!: (text: string) => void;
	let key!: (key: "Tab" | "ArrowUp" | "ArrowDown") => void;
	let submit: ((intent?: "ctrl") => boolean) | undefined;
	const view = render(() => (
		<>
			<TerminalKeybar
				sessionId={sid}
				sessionExists
				agentType={props.agentType ?? "claude"}
				onSubmitRequest={(intent) => submit?.(intent) ?? false}
			/>
			<CommandInput
				sessionId={sid}
				stateKnown
				sessionExists
				agentType="claude"
				managedSession
				{...props}
				onRegisterInsertText={(fn) => {
					insert = fn;
				}}
				onRegisterInputKey={(fn) => {
					key = fn;
				}}
				onRegisterSubmit={(fn) => {
					submit = fn;
				}}
			/>
		</>
	));
	return {
		...view,
		insert: (text: string) => insert(text),
		key: (value: "Tab" | "ArrowUp" | "ArrowDown") => key(value),
	};
}
it.each([false, true])(
	"keeps unknown and agent edits local and retries a timed-out whole keyed request across waiting=%s",
	async (initialWaiting) => {
		const { requests, host } = recordingHttpHost();
		const [known, setKnown] = createSignal(false);
		const [waiting, setWaiting] = createSignal(initialWaiting);
		sessions.add("delivery-fixture");
		let insert!: (text: string) => void;
		render(() => (
			<CommandInput
				sessionId="delivery-fixture"
				agentType="claude"
				stateKnown={known()}
				awaitingInput={waiting()}
				managedSession
				sessionExists
				onRegisterInsertText={(fn) => {
					insert = fn;
				}}
			/>
		));
		insert("whole draft");
		await Promise.resolve();
		expect(requests).toEqual([]);
		setKnown(true);
		fireEvent.click(screen.getByRole("button", { name: "Send" }));
		await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe("Type a command..."));
		expect(requests.map(({ body }) => [body.composer_action, body.input])).toEqual([
			[initialWaiting ? "reply" : "queue", "whole draft"],
		]);
		expect(requests[0].body.idempotency_key).toEqual(expect.any(String));
		insert("retry draft");
		host.cut = true;
		vi.useFakeTimers();
		fireEvent.click(screen.getByRole("button", { name: "Send" }));
		await vi.advanceTimersByTimeAsync(10_001);
		expect(screen.getByRole("textbox").textContent).toBe("retry draft");
		expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(false);
		const previous = requests.at(-1)!.body;
		host.cut = false;
		setWaiting(!initialWaiting);
		fireEvent.click(screen.getByRole("button", { name: "Send" }));
		await vi.advanceTimersByTimeAsync(1);
		expect(requests.at(-1)!.body).toMatchObject({
			input: "retry draft",
			composer_action: initialWaiting ? "queue" : "reply",
			idempotency_key: previous.idempotency_key,
		});
		expect(screen.getByRole("textbox").textContent).toBe("Type a command...");
		vi.useRealTimers();
	},
);
it("replaces slash filters and selections with full revision-checked text, then clears through the same operation", async () => {
	const { requests } = recordingHttpHost();
	const view = mountComposer("slash-delivery", {
		slashItems: [{ command: "/help", description: "Show help", highlighted: true }],
	});
	view.insert("/");
	await waitFor(() => expect(requests).toHaveLength(1));
	view.insert("he");
	await waitFor(() => expect(requests).toHaveLength(2));
	fireEvent.click(screen.getByRole("button", { name: /\/help/ }));
	await waitFor(() => expect(requests).toHaveLength(3));
	view.insert("ordinary arguments");
	await Promise.resolve();
	expect(requests).toHaveLength(3);
	fireEvent.click(screen.getByRole("button", { name: "Close slash menu" }));
	await waitFor(() => expect(requests).toHaveLength(4));
	expect(requests.map(({ path, body }) => [path, body.composer_action, body.input, body.expected_revision])).toEqual([
		["/sessions/slash-delivery/submit", "replace", "/", 0],
		["/sessions/slash-delivery/submit", "replace", "/he", 2],
		["/sessions/slash-delivery/submit", "replace", "/help ", 4],
		["/sessions/slash-delivery/submit", "replace", "", 6],
	]);
});
it("routes plain keybar Enter through Send without a raw native Enter", async () => {
	const { requests } = recordingHttpHost();
	const view = mountComposer("keybar-delivery");
	view.insert("local command");
	fireEvent.click(screen.getByRole("button", { name: "↵" }));
	await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe("Type a command..."));
	expect(requests.map(({ body }) => [body.composer_action, body.input])).toEqual([["queue", "local command"]]);
});
it("keeps a local draft after Tab and reload when host input is unknown instead of guessing from a screen echo", async () => {
	const { requests, host } = recordingHttpHost();
	const first = mountComposer("reload-delivery", { ptyInputLine: "unrelated screen text" });
	first.insert("hel");
	first.key("Tab");
	await waitFor(() => expect(requests).toHaveLength(2));
	expect(requests.map(({ body }) => [body.composer_action, body.input, body.data])).toEqual([
		["replace", "hel", undefined],
		[undefined, undefined, "\t"],
	]);
	host.inputLine = "hello completed";
	first.unmount();
	mountComposer("reload-delivery", { ptyInputLine: "hello completed" });
	fireEvent.click(screen.getByRole("button", { name: "Send" }));
	await waitFor(() => expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(false));
	expect(screen.getByRole("textbox").textContent).toBe("hel");
	expect(requests).toHaveLength(2);
});
it("adopts a nonempty host only into an empty local composer and refuses conflicting restored text", async () => {
	const { requests, snapshots, host } = recordingHttpHost();
	host.inputLine = "desktop text";
	const first = mountComposer("adopt-host");
	await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe("desktop text"));
	first.unmount();
	localStorage.setItem(
		"tuic-mobile-dictation-partial:adopt-host",
		JSON.stringify({ text: "phone text", savedAt: Date.now() }),
	);
	mountComposer("adopt-host");
	await waitFor(() => expect(snapshots).toHaveLength(2));
	fireEvent.click(screen.getByRole("button", { name: "Send" }));
	await waitFor(() => expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(false));
	expect(screen.getByRole("textbox").textContent).toBe("phone text");
	expect(requests).toEqual([]);
});
it.each(["/he", "ordinary draft"])(
	"preserves the newer local draft when a disposed transfer is acknowledged: %s",
	async (text) => {
		const { requests, host } = recordingHttpHost();
		let release!: () => void;
		host.writeReply = new Promise<void>((resolve) => {
			release = resolve;
		});
		const queued: string[] = [];
		const old = mountComposer("late-receipt", { onQueued: (sid) => queued.push(sid) });
		old.insert(text);
		if (!text.startsWith("/")) fireEvent.click(screen.getByRole("button", { name: "Send" }));
		await waitFor(() => expect(requests).toHaveLength(1));
		old.unmount();
		const current = mountComposer("late-receipt");
		current.insert(" newer local paragraph");
		release();
		if (!text.startsWith("/")) await waitFor(() => expect(queued).toEqual(["late-receipt"]));
		await new Promise((resolve) => setTimeout(resolve, 1));
		expect(JSON.parse(localStorage.getItem("tuic-mobile-dictation-partial:late-receipt")!).text).toBe(
			`${text} newer local paragraph`,
		);
	},
);
it("keeps Codex Ctrl+Enter as a local newline rather than generic Send", async () => {
	const { requests } = recordingHttpHost();
	const view = mountComposer("codex-newline", { agentType: "codex" });
	view.insert("unfinished");
	fireEvent.click(screen.getByRole("button", { name: "Ctrl" }));
	fireEvent.click(screen.getByRole("menuitem", { name: "Ctrl+Enter" }));
	await new Promise((resolve) => setTimeout(resolve, 1));
	expect(requests).toEqual([]);
	view.insert("next line");
	fireEvent.click(screen.getByRole("button", { name: "Send" }));
	await waitFor(() => expect(screen.getByRole("textbox").textContent).toBe("Type a command..."));
	expect(requests.map(({ body }) => [body.composer_action, body.input])).toEqual([["queue", "unfinished\nnext line"]]);
});
it("transfers ego Ctrl+Enter as native steering, never as generic queued Send", async () => {
	const { requests } = recordingHttpHost();
	const view = mountComposer("ego-steer", { agentType: "ego" });
	view.insert("steer text");
	fireEvent.click(screen.getByRole("button", { name: "Ctrl" }));
	fireEvent.click(screen.getByRole("menuitem", { name: "Ctrl+Enter" }));
	await waitFor(() => expect(requests).toHaveLength(2));
	expect(requests.map(({ body }) => [body.composer_action, body.input, body.data])).toEqual([
		["replace", "steer text", undefined],
		[undefined, undefined, "\x1b[13;5u"],
	]);
});
