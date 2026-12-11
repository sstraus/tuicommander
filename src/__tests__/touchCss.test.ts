import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

// Computed-style checks of the touch stylesheets (#1329-a31a). happy-dom has no
// finger, so what a tablet scrolls is read from the cascade the browser would
// apply. Each case names the tablet bug it catches.

const css = (file: string) => readFileSync(resolve(__dirname, "..", file), "utf8");

afterEach(() => {
	document.head.innerHTML = "";
	document.body.innerHTML = "";
});

/** Index just past the `}` that closes the block opened at `open`. */
const blockEnd = (source: string, open: number) => {
	let depth = 0;
	for (let i = open; i < source.length; i++) {
		if (source[i] === "{") depth++;
		else if (source[i] === "}" && --depth === 0) return i + 1;
	}
	throw new Error("unbalanced css");
};

type Device = "touch" | "hover";

/**
 * happy-dom cannot evaluate `(hover: ...)`, so resolve the queries by hand: a touch
 * device applies `(hover: none)` blocks (unwrapped), a hover-capable device applies
 * `(hover: hover)` blocks; the other kind is dropped.
 */
const forDevice = (source: string, device: Device) => {
	const applies = device === "touch" ? "none" : "hover";
	let out = source;
	for (;;) {
		const m = /@media \(hover: (none|hover)\)\s*\{/.exec(out);
		if (!m) return out;
		const open = m.index + m[0].length - 1;
		const end = blockEnd(out, open);
		const body = m[1] === applies ? out.slice(open + 1, end - 1) : "";
		out = out.slice(0, m.index) + body + out.slice(end);
	}
};

const addCss = (source: string, device: Device = "touch") => {
	const style = document.createElement("style");
	style.textContent = forDevice(source, device);
	document.head.appendChild(style);
};

describe("touch stylesheet contract (#1329-a31a)", () => {
	// Catches: the global touch-action blocking panning (iOS) or pinch-zoom on a
	// touch device, and any panel element inheriting a stricter value from it.
	it("an ordinary element on a touch device can pan and pinch-zoom", () => {
		addCss(css("global.css"));
		document.body.innerHTML = '<div id="panel"><div id="row"></div></div>';
		const value = getComputedStyle(document.getElementById("row") as HTMLElement).touchAction;
		expect(value).toBe("pan-x pan-y pinch-zoom");
	});

	// Catches: the swipe-revealed tray (replaces the always-visible touch actions)
	// staying hidden or non-interactive once the row is swiped open, and the legacy
	// hover actions leaking into the touch row next to it.
	it("sidebar branch actions are visible and hit-testable once the row is swiped open on a touch device", () => {
		addCss(css("components/Sidebar/Sidebar.module.css"));
		document.body.innerHTML =
			'<div class="sidebar" data-density="compact"><div class="branchSwipeRow branchSwipeOpen" data-touch="true">' +
			'<div class="branchActions"></div><div class="branchSwipeActions"><button class="branchMoreBtn"></button></div>' +
			"</div></div>";
		const tray = getComputedStyle(document.querySelector(".branchSwipeActions") as HTMLElement);
		expect(tray.display).toBe("flex");
		expect(["", "1"]).toContain(tray.opacity);
		expect(["", "auto"]).toContain(tray.pointerEvents);
		const button = getComputedStyle(document.querySelector(".branchMoreBtn") as HTMLElement);
		expect(button.display).toBe("flex");
		expect(getComputedStyle(document.querySelector(".branchActions") as HTMLElement).display).toBe("none");
	});

	// Catches: a + button with a long-press agent list left pannable, so a finger
	// wobble raises pointercancel and cancels the press timer (long press never opens).
	it.each([
		["components/Sidebar/Sidebar.module.css", "branchAddBtn"],
		["components/TabBar/TabBar.module.css", "newBtn"],
	])("%s .%s opts out of panning on a touch device", (file, className) => {
		addCss(css(file));
		document.body.innerHTML = `<button class="${className}"></button>`;
		expect(getComputedStyle(document.querySelector("button") as HTMLElement).touchAction).toBe("none");
	});

	// Catches: attach/send buttons staying vertically centred when the mobile
	// composer grows to several lines, instead of sticking to the bottom edge.
	it("mobile command composer row aligns its buttons to the bottom of a growing input", () => {
		addCss(css("mobile/components/CommandInput.module.css"));
		document.body.innerHTML =
			'<div class="form"><button class="attach"></button><textarea class="input"></textarea><button class="send"></button></div>';
		expect(getComputedStyle(document.querySelector(".form") as HTMLElement).alignItems).toBe("flex-end");
	});

	// Catches: the AI Chat composer row (shared by the mobile chat screen) centring
	// its Park/Send buttons against a multi-line textarea.
	it("AI chat composer row aligns its buttons to the bottom of a growing textarea", () => {
		addCss(css("components/AIChatPanel/AIChatPanel.module.css"));
		document.body.innerHTML =
			'<div class="inputArea"><div class="inputBody"><textarea class="textarea"></textarea></div><button class="sendBtn"></button></div>';
		expect(getComputedStyle(document.querySelector(".inputArea") as HTMLElement).alignItems).toBe("flex-end");
	});
});

describe("touch stylesheet on a hover-capable device (#1329-a31a)", () => {
	// Catches: the touch-action restriction escaping its (hover: none) block and
	// disabling pinch/double-tap gestures on laptops and desktop touchscreens.
	it("global.css leaves touch-action untouched for an ordinary element", () => {
		addCss(css("global.css"), "hover");
		document.body.innerHTML = '<div id="row"></div>';
		expect(getComputedStyle(document.getElementById("row") as HTMLElement).touchAction).not.toMatch(/pan-x/);
	});

	// Catches: the touch-only sidebar rule leaking to hover-capable desktops
	// (actions permanently visible with a mouse).
	it("idle sidebar branch actions stay hidden and click-through until hover", () => {
		addCss(css("components/Sidebar/Sidebar.module.css"), "hover");
		document.body.innerHTML =
			'<div class="sidebar" data-density="compact"><div class="branchItem"><div class="branchActions"></div></div></div>';
		const actions = getComputedStyle(document.querySelector(".branchActions") as HTMLElement);
		expect(actions.opacity).toBe("0");
		expect(actions.pointerEvents).toBe("none");
	});
});
