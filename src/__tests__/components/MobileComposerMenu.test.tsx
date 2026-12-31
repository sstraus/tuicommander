import { readFileSync } from "node:fs";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { MobileComposerMenu } from "../../mobile/components/MobileComposerMenu";

afterEach(() => {
	cleanup();
	document.head.querySelector("[data-test-style]")?.remove();
});

// Catches: a menu placed from a wider ancestor opens away from the plus button when the queue list is above the row.
it("places the open menu from the box of the plus button", () => {
	const style = document.createElement("style");
	style.dataset.testStyle = "";
	style.textContent = readFileSync("src/mobile/components/MobileComposerMenu.module.css", "utf8");
	document.head.append(style);
	render(() => (
		<div data-testid="composer" style={{ position: "relative" }}>
			<p>Queued inputs</p>
			<MobileComposerMenu onPark={() => {}} />
		</div>
	));
	const plus = screen.getByRole("button", { name: "More composer actions" });
	fireEvent.click(plus);
	const menu = screen.getByRole("menu", { name: "Composer actions" });
	expect(getComputedStyle(menu).position).toBe("absolute");
	let anchor = menu.parentElement!;
	while (!["relative", "absolute", "fixed"].includes(getComputedStyle(anchor).position)) anchor = anchor.parentElement!;
	expect(anchor.contains(plus)).toBe(true);
	expect(anchor.textContent).not.toContain("Queued inputs");
});

// Catches: a blocked draft disables the plus button, so a running turn cannot be stopped from the phone.
it("offers Stop first while the draft is blocked, and only while a turn runs", () => {
	const stop = vi.fn();
	const blocked = { disabled: true, onPark: () => {}, onSteer: () => {} };
	const running = render(() => <MobileComposerMenu {...blocked} onStop={stop} />);
	fireEvent.click(screen.getByRole("button", { name: "More composer actions" }));
	const entries = screen.getAllByRole<HTMLButtonElement>("menuitem");
	expect(entries.map((entry) => [entry.textContent, entry.disabled])).toEqual([
		["Stop", false],
		["Park draft", true],
		["Steer", true],
	]);
	fireEvent.click(entries[0]);
	expect(stop).toHaveBeenCalledOnce();
	expect(screen.queryByRole("menu")).toBeNull();
	running.unmount();

	render(() => <MobileComposerMenu {...blocked} />);
	expect(screen.getByRole<HTMLButtonElement>("button", { name: "More composer actions" }).disabled).toBe(true);
});

// Catches: a capability update replaces or moves a pressed row before the browser emits its click.
it("keeps open menu rows in order and disables missing actions until the next opening", () => {
	const [available, setAvailable] = createSignal(true);
	const [running, setRunning] = createSignal(false);
	const [version, setVersion] = createSignal("old");
	const [receipt, setReceipt] = createSignal("");
	render(() => (
		<>
			<MobileComposerMenu
				onAttach={available() ? () => {} : undefined}
				onPark={available() ? () => {} : undefined}
				onQueue={available() ? () => setReceipt(`queued ${version()}`) : undefined}
				onSteer={available() ? () => {} : undefined}
				onCommands={available() ? () => {} : undefined}
				onStop={running() ? () => {} : undefined}
			/>
			<output aria-label="Command receipt">{receipt()}</output>
		</>
	));
	const trigger = screen.getByRole("button", { name: "More composer actions" });
	fireEvent.click(trigger);
	const rows = screen.getAllByRole<HTMLButtonElement>("menuitem");
	const names = ["Attach file", "Take photo", "Park draft", "Queue", "Steer", "Commands (/)"];
	expect(rows.map((row) => row.textContent)).toEqual(names);
	setAvailable(false);
	setRunning(true);
	expect(screen.getAllByRole("menuitem")).toEqual(rows);
	expect(rows.map((row) => [row.textContent, row.isConnected, row.disabled])).toEqual(
		names.map((name) => [name, true, true]),
	);
	setVersion("current");
	setAvailable(true);
	expect(screen.getAllByRole("menuitem")).toEqual(rows);
	expect(rows.map((row) => row.disabled)).toEqual([false, false, false, false, false, false]);
	fireEvent.click(rows[3]);
	expect(screen.getByLabelText("Command receipt").textContent).toBe("queued current");
	fireEvent.click(trigger);
	expect(screen.getAllByRole("menuitem").map((row) => row.textContent)).toEqual(["Stop", ...names]);
});
