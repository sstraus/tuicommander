import { fireEvent } from "@solidjs/testing-library";
import { vi } from "vitest";
import { terminalsStore } from "../../stores/terminals";

/** A focused terminal behind a dialog. `pty` holds what the shell received, from the
 *  terminal input or from the global key redirect. */
export function focusedTerminal() {
	const input = document.createElement("input");
	const terminal = { input, pty: "", remove };
	// CanvasTerminal consumes the keys that it writes to the PTY.
	input.addEventListener("keydown", (event) => {
		event.stopPropagation();
		terminal.pty += event.key;
	});
	document.body.append(input);
	const active = vi.spyOn(terminalsStore, "getActive").mockReturnValue({
		ref: { focus: () => input.focus(), write: (text: string) => (terminal.pty += text) },
	} as unknown as ReturnType<typeof terminalsStore.getActive>);
	function remove() {
		active.mockRestore();
		input.remove();
	}
	input.focus();
	return terminal;
}

/** Press keys where the focus is, with the browser's activation of a focused button. */
export function press(...keys: string[]) {
	for (const key of keys) {
		const target = document.activeElement ?? document.body;
		const allowed = fireEvent.keyDown(target, { key });
		if (allowed && (key === "Enter" || key === " ") && target instanceof HTMLButtonElement) target.click();
	}
}
