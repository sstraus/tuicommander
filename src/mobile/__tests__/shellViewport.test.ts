import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { trackShellViewport } from "../shellViewport";

/**
 * Story 3819. Sizes and event orders recorded on iOS 27.0 (iPhone 17 Pro, Home Screen app).
 * The composer is the last row of the shell in every phone view, so its bottom is the shell bottom.
 */
const SCREEN = 812;
const WITH_KEYBOARD = 416;
const REVEAL = SCREEN - WITH_KEYBOARD;

/** The part of iOS that moves the page: `pan` is what is on the glass, whatever the script knows. */
class Phone extends EventTarget {
	height = SCREEN;
	offsetTop = 0;
	pan = 0;
	/** iOS keeps the old `offsetTop` for some frames after `scrollTo`. */
	staleOffset = false;

	private css(name: string): number {
		return Number.parseFloat(document.documentElement.style.getPropertyValue(name));
	}
	composerBottom = () => this.css("--app-top") + this.css("--app-height") - this.pan;
	resize(height: number) {
		this.height = height;
		this.dispatchEvent(new Event("resize"));
	}
	/** iOS moves the page before the script hears about it. */
	move(pan: number) {
		this.pan = pan;
	}
	reportMove() {
		this.offsetTop = this.pan;
		window.dispatchEvent(new Event("scroll"));
		this.dispatchEvent(new Event("scroll"));
	}
	scrollTo = (_x: number, y: number) => {
		this.pan = y;
		if (!this.staleOffset) this.offsetTop = y;
	};
}

describe("phone shell with the on-screen keyboard", () => {
	let phone: Phone;
	let field: HTMLElement;
	let fieldBottom: () => number;
	let stop: () => void;
	const frame = () => vi.advanceTimersByTime(20);

	beforeEach(() => {
		vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "requestAnimationFrame", "cancelAnimationFrame"] });
		phone = new Phone();
		vi.stubGlobal("visualViewport", phone);
		vi.stubGlobal("innerHeight", SCREEN);
		vi.stubGlobal("scrollTo", phone.scrollTo);
		vi.spyOn(window, "scrollY", "get").mockImplementation(() => phone.pan);
		field = document.body.appendChild(document.createElement("textarea"));
		fieldBottom = phone.composerBottom;
		field.getBoundingClientRect = () => ({ bottom: fieldBottom() }) as DOMRect;
		stop = trackShellViewport();
		frame();
		field.focus();
	});
	afterEach(() => {
		stop();
		field.remove();
		document.documentElement.removeAttribute("style");
		vi.restoreAllMocks();
		vi.unstubAllGlobals();
		vi.useRealTimers();
	});

	it("keeps the composer on the keyboard when iOS moves the page after the resize and the page is late", () => {
		phone.resize(WITH_KEYBOARD);
		frame();
		phone.move(REVEAL);
		// Nothing has told the script yet: this is what the user sees while the page is busy.
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
		phone.reportMove();
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
		vi.advanceTimersByTime(1000);
		expect([phone.composerBottom(), phone.pan]).toEqual([WITH_KEYBOARD, 0]);
	});

	it("does not add the old viewport offset after the page is back at the top", () => {
		phone.staleOffset = true;
		phone.move(REVEAL);
		phone.offsetTop = REVEAL;
		phone.resize(WITH_KEYBOARD);
		frame();
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
		phone.offsetTop = 0;
		phone.dispatchEvent(new Event("scroll"));
		vi.advanceTimersByTime(1000);
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
	});

	it("fills the screen again when the keyboard closes, and reopens the same way", () => {
		for (let round = 0; round < 2; round++) {
			field.focus();
			phone.resize(WITH_KEYBOARD);
			phone.move(REVEAL);
			phone.reportMove();
			vi.advanceTimersByTime(1000);
			expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
			field.blur();
			phone.resize(SCREEN);
			frame();
			expect(phone.composerBottom()).toBe(SCREEN);
		}
	});

	it("shrinks at once for a field that the keyboard does not cover", () => {
		fieldBottom = () => 106;
		phone.resize(WITH_KEYBOARD);
		frame();
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
	});

	it("shrinks after a short wait when iOS does not move the page", () => {
		phone.resize(WITH_KEYBOARD);
		vi.advanceTimersByTime(300);
		expect(phone.composerBottom()).toBe(WITH_KEYBOARD);
	});
});
