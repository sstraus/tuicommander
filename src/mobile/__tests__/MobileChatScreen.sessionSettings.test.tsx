// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { createAcpChat } = vi.hoisted(() => ({ createAcpChat: vi.fn() }));
vi.mock("../../invoke", () => ({ invoke: vi.fn() }));
vi.mock("../../stores/settings", () => ({
	settingsStore: { hydrate: vi.fn(async () => {}), state: { chatMuteIntermediateText: true } },
}));
vi.mock("../../components/AIChatPanel/useAcpChat", () => ({ createAcpChat }));

import { aiChatDraft } from "../../components/AIChatPanel/draft";
import { MobileChatScreen } from "../screens/MobileChatScreen";

function published(model: string) {
	return [
		{
			configId: "model",
			name: "Model",
			type: "select" as const,
			currentValue: model,
			options: [
				{ value: "openai/gpt-6.2-sol", name: "gpt-6.2-sol" },
				{ value: "openai/gpt-6.3", name: "gpt-6.3" },
				...["openai-codex/gpt-6.2-sol-fast", "openai-codex/gpt-6.2-sol-ultrafast", "openai-codex/gpt-6-luna-fast"].map(
					(id) => ({ value: id, name: id }),
				),
			],
		},
		{
			configId: "effort",
			name: "Reasoning",
			type: "select" as const,
			currentValue: "medium",
			options: [{ value: "medium", name: "medium" }],
		},
		{
			configId: "mode",
			name: "Mode",
			type: "select" as const,
			currentValue: "yolo",
			options: [{ value: "yolo", name: "yolo" }],
		},
	];
}

function chat(configOptions: () => ReturnType<typeof published>, setOption: unknown) {
	return {
		phase: () => "live",
		root: () => "/home/boss/Gits",
		connectionId: () => "connection-1",
		sessionId: () => "current",
		entries: () => [],
		busy: () => false,
		queuedPrompts: () => [],
		sendingPrompts: () => [],
		retrySending: vi.fn(),
		held: () => false,
		gap: () => null,
		error: () => null,
		clearError: vi.fn(),
		isStreaming: () => true,
		interactions: () => [],
		sessions: () => [{ sessionId: "current", cwd: "/repo", title: "Current work" }],
		capabilities: () => ({ list: true, load: true }),
		configOptions,
		setOption,
		selectSession: vi.fn(async () => {}),
		startSession: vi.fn(),
		ensureStarted: vi.fn(async () => {}),
		send: vi.fn(),
		cancel: vi.fn(),
		recover: vi.fn(),
	};
}

beforeEach(() => {
	aiChatDraft.reset();
	history.replaceState(null, "", "/mobile");
});
afterEach(() => cleanup());

// Catches: the phone footer renders the ego model as inert text, so the session model cannot be changed from mobile.
it("changes the ego model from the phone footer and shows the new model", async () => {
	const [configOptions, setConfigOptions] = createSignal(published("openai/gpt-6.2-sol"));
	// The store answers a set_config_option with the session's new snapshot.
	const setOption = vi.fn(async (configId: string, value: { type: "id"; value: string }) => {
		if (configId === "model") setConfigOptions(published(value.value));
	});
	createAcpChat.mockReturnValue(chat(configOptions, setOption));
	render(() => <MobileChatScreen />);

	const summary = screen.getByRole("button", { name: "Change model, reasoning and mode" });
	expect(summary.textContent).toBe("gpt-6.2-sol · medium · yolo");
	fireEvent.click(summary);
	const dialog = screen.getByRole("dialog", { name: "Session settings" });
	const model = dialog.querySelector('select[aria-label="Model"]') as HTMLSelectElement;
	fireEvent.change(model, { target: { value: "openai/gpt-6.3" } });

	expect(setOption).toHaveBeenCalledExactlyOnceWith("model", { type: "id", value: "openai/gpt-6.3" });
	await waitFor(() =>
		expect(screen.getByRole("button", { name: "Change model, reasoning and mode" }).textContent).toBe(
			"gpt-6.3 · medium · yolo",
		),
	);
});

// Catches: published speed variants display raw slugs or send a rewritten ID.
it("labels and applies the speed variants advertised by ego", async () => {
	const [options, setOptions] = createSignal(published("openai/gpt-6.2-sol"));
	const setOption = vi.fn(async (_id: string, value: { type: "id"; value: string }) => {
		setOptions(published(value.value));
	});
	createAcpChat.mockReturnValue(chat(options, setOption));
	render(() => <MobileChatScreen />);
	const summary = screen.getByRole("button", { name: "Change model, reasoning and mode" });
	fireEvent.click(summary);
	const model = screen.getByRole("combobox", { name: "Model" }) as HTMLSelectElement;
	expect([...model.options].map((option) => option.textContent)).toEqual([
		"gpt-6.2-sol",
		"gpt-6.3",
		"openai-codex/gpt-6.2-sol (Fast)",
		"openai-codex/gpt-6.2-sol (Ultrafast)",
		"openai-codex/gpt-6-luna (Fast)",
	]);
	fireEvent.change(model, { target: { value: "openai-codex/gpt-6.2-sol-ultrafast" } });
	expect(setOption).toHaveBeenCalledExactlyOnceWith("model", {
		type: "id",
		value: "openai-codex/gpt-6.2-sol-ultrafast",
	});
	await waitFor(() => expect(summary.textContent).toBe("gpt-6.2-sol (Ultrafast) · medium · yolo"));
	await waitFor(() => expect(screen.queryByRole("dialog", { name: "Session settings" })).toBeNull());
});
