// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it } from "vitest";
import { Composer } from "../../components/AIChatPanel/Composer";
import type { AcpChat } from "../../components/AIChatPanel/useAcpChat";
import { ComposeInformation } from "../../components/shared/ComposeInformation";
import type { ComposeCommand, ComposePort } from "../../components/shared/composeControlLogic";

afterEach(cleanup);

// Catches: a refresh of the port that replaces, moves or retargets a pressed button of the context
// box in the phone menu, so that the tap is lost or runs another command.
it("keeps the context buttons of the phone menu through a refresh and runs the current command", () => {
	const ran: string[] = [];
	const command = (name: string, version: string): ComposeCommand => ({
		name,
		description: name,
		run: () => ran.push(`${name} ${version}`),
	});
	const [compact, setCompact] = createSignal<ComposeCommand | undefined>(command("compact", "old"));
	const [reset, setReset] = createSignal<ComposeCommand | undefined>(command("clear", "old"));
	const port = {
		context: { available: () => true, usage: () => null, open: () => true, setOpen: () => {}, reset, compact },
	} as unknown as ComposePort;
	render(() => <ComposeInformation port={port} embedded />);
	const buttons = screen.getAllByRole<HTMLButtonElement>("button");
	const shown = () => buttons.map((button) => [button.textContent, button.isConnected, button.disabled]);

	setCompact(undefined);
	setReset(command("clear", "current"));
	expect(screen.getAllByRole("button")).toEqual(buttons);
	expect(shown()).toEqual([
		["Compact context", true, true],
		["Fresh start", true, false],
	]);
	fireEvent.click(buttons[0]);
	fireEvent.click(buttons[1]);
	setCompact(command("compact", "current"));
	expect(screen.getAllByRole("button")).toEqual(buttons);
	fireEvent.click(buttons[0]);
	expect(ran).toEqual(["clear current", "compact current"]);
});

// Catches: the phone menu keeps the offer of its first opening, so a compact command that the agent
// announces later never appears.
it("offers in the next opening a command that was announced after the first one", () => {
	const [announced, setAnnounced] = createSignal<{ name: string; description: string }[]>([]);
	const chat = {
		sessionId: () => "session-a",
		connectionId: () => "connection-a",
		phase: () => "live",
		busy: () => false,
		held: () => false,
		usage: () => null,
		capabilities: () => ({ egoCompactVersion: null }),
		availableCommands: announced,
		operatingRepo: () => null,
		sendingPrompts: () => [],
		queue: { enabled: () => false, items: () => [] },
		configOptions: () => [],
		modes: () => null,
	} as unknown as AcpChat;
	render(() => <Composer chat={chat} mobileAttachments />);
	const trigger = screen.getByRole("button", { name: "More composer actions" });
	const compact = () => !!screen.queryByRole("button", { name: "Compact context", hidden: true });
	fireEvent.click(trigger);
	expect(compact()).toBe(false);
	setAnnounced([{ name: "compact", description: "Compact" }]);
	expect(compact()).toBe(false);
	fireEvent.click(trigger);
	fireEvent.click(trigger);
	expect(compact()).toBe(true);
});
