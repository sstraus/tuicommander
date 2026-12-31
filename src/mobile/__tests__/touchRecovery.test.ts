import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../../__tests__/mocks/tauri";
import { TerminalKeybar } from "../components/TerminalKeybar";
import { installMobileTouchRecovery } from "../touchRecovery";
import type { ChoicePrompt } from "../useSessions";

let dispose: () => void;
let button: HTMLButtonElement;
let receipt: HTMLOutputElement;
let hit: Element | null;

// Pointer fields follow the recorded native iOS contact/click shape: the
// compatibility click keeps pointerId but reports pointerType "mouse", detail 1.
function pointer(type: string, id = 1191548274, options: PointerEventInit = {}, target: Element = button) {
	const event = new PointerEvent(type, {
		bubbles: true,
		cancelable: true,
		pointerId: id,
		pointerType: type === "click" ? "mouse" : "touch",
		isPrimary: true,
		button: 0,
		clientX: 126,
		clientY: 701,
		detail: type === "click" ? 1 : 0,
		...options,
	});
	// happy-dom has no native input source. Trust/default synthesis is checked
	// separately in the simulator, not established by this DOM harness.
	Object.defineProperty(event, "isTrusted", { value: true });
	target.dispatchEvent(event);
	return event;
}

async function press(id?: number) {
	pointer("pointerdown", id);
	await vi.advanceTimersByTimeAsync(200);
	pointer("pointerup", id);
	await Promise.resolve();
}

beforeEach(() => {
	vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
	button = document.createElement("button");
	button.type = "button";
	button.textContent = "Send";
	receipt = document.createElement("output");
	receipt.textContent = "0";
	button.addEventListener("click", () => {
		receipt.textContent = String(Number(receipt.textContent) + 1);
	});
	document.body.append(button, receipt);
	hit = button;
	// DOM environments have no layout/hit testing; only native tests can prove it.
	vi.spyOn(document, "elementFromPoint").mockImplementation(() => hit);
	dispose = installMobileTouchRecovery();
});

afterEach(() => {
	dispose();
	document.body.replaceChildren();
	vi.restoreAllMocks();
	vi.useRealTimers();
});

// Catches: running the fallback even though a delayed native click already arrived.
it("leaves a native click inside the measured wait as the only Send", async () => {
	await press();
	await vi.advanceTimersByTimeAsync(181);
	pointer("click");
	await vi.advanceTimersByTimeAsync(1000);
	expect(receipt.textContent).toBe("1");
});

// Catches: a lost click never reaches the control's existing handler.
it.each(["Kill", "Send"])("recovers missing %s once and suppresses its late native mouse-type click", async (label) => {
	button.textContent = label;
	await press();
	await vi.advanceTimersByTimeAsync(249);
	expect(receipt.textContent).toBe("0");
	await vi.advanceTimersByTimeAsync(1);
	expect(receipt.textContent).toBe("1");
	await vi.advanceTimersByTimeAsync(5000);
	const late = pointer("click");
	expect([receipt.textContent, late.defaultPrevented]).toEqual(["1", true]);
});

// Catches: tracking only the latest contact permits a previous late Kill to run twice.
it("deduplicates two recovered gestures when native clicks arrive in reverse order", async () => {
	await press(11);
	await vi.advanceTimersByTimeAsync(250);
	await press(12);
	await vi.advanceTimersByTimeAsync(250);
	pointer("click", 12);
	pointer("click", 11);
	expect(receipt.textContent).toBe("2");
});

// Catches: synthesized activation leaks into a canceled or no-longer-valid contact.
it.each([
	"scroll",
	"cancel",
	"second finger",
	"movement",
	"long press",
	"disabled during press",
	"removed and reinserted",
	"release outside",
	"prevented pointerdown",
	"prevented touchend",
	"selection",
	"contextmenu",
	"blur",
	"hidden during wait",
])("does not recover after %s", async (cause) => {
	if (cause === "prevented pointerdown") button.addEventListener("pointerdown", (event) => event.preventDefault());
	pointer("pointerdown");
	await vi.advanceTimersByTimeAsync(cause === "long press" ? 500 : 100);
	if (cause === "scroll") document.dispatchEvent(new Event("scroll"));
	if (cause === "cancel") pointer("pointercancel");
	if (cause === "second finger") {
		pointer("pointerdown", 22, { isPrimary: false });
		pointer("pointerup", 22, { isPrimary: false });
	}
	if (cause === "movement") pointer("pointermove", undefined, { clientX: 145 });
	if (cause === "disabled during press") {
		button.disabled = true;
		button.disabled = false;
	}
	if (cause === "removed and reinserted") {
		button.remove();
		document.body.append(button);
	}
	if (cause === "release outside") hit = document.body;
	if (cause === "selection") {
		const range = document.createRange();
		range.selectNodeContents(button);
		document.getSelection()?.addRange(range);
		document.dispatchEvent(new Event("selectionchange"));
	}
	if (cause === "contextmenu") button.dispatchEvent(new Event("contextmenu", { bubbles: true }));
	if (cause === "blur") window.dispatchEvent(new Event("blur"));
	pointer("pointerup");
	if (cause === "prevented touchend") {
		button.addEventListener("touchend", (event) => event.preventDefault());
		button.dispatchEvent(new TouchEvent("touchend", { bubbles: true, cancelable: true, touches: [] }));
	}
	if (cause === "hidden during wait") button.hidden = true;
	await vi.advanceTimersByTimeAsync(1000);
	expect(receipt.textContent).toBe("0");
	document.getSelection()?.removeAllRanges();
});

// Catches: recovering native-default controls invokes a second picker/navigation/edit.
it.each(["input", "select", "textarea", "a", "label"])("does not synthesize activation on %s", async (tag) => {
	const element = document.createElement(tag);
	if (element instanceof HTMLInputElement) element.type = "file";
	if (element instanceof HTMLAnchorElement) element.href = "#destination";
	element.setAttribute("role", "button");
	element.addEventListener("click", () => {
		receipt.textContent = "unexpected activation";
	});
	document.body.append(element);
	hit = element;
	pointer("pointerdown", 33, {}, element);
	await vi.advanceTimersByTimeAsync(200);
	pointer("pointerup", 33, {}, element);
	await vi.advanceTimersByTimeAsync(1000);
	expect(receipt.textContent).toBe("0");
});

// Catches: treating every click on a recovered target as a duplicate blocks accessibility.
it("leaves keyboard and assistive detail-zero clicks untouched after recovery", async () => {
	await press();
	await vi.advanceTimersByTimeAsync(250);
	pointer("click", -1, { pointerType: "", detail: 0 });
	button.click();
	expect(receipt.textContent).toBe("3");
	pointer("click");
	expect(receipt.textContent).toBe("3");
});

// Catches: recovery prevents a genuine mouse gesture from using the existing handler.
it("does not recover mouse contacts or change their native click", async () => {
	pointer("pointerdown", 1, { pointerType: "mouse" });
	pointer("pointerup", 1, { pointerType: "mouse" });
	await vi.advanceTimersByTimeAsync(1000);
	expect(receipt.textContent).toBe("0");
	pointer("click", 1);
	expect(receipt.textContent).toBe("1");
});

// Catches: a timer from a disposed mobile root runs a control in the next page.
it("cancels the pending activation when the mobile root is disposed", async () => {
	await press();
	dispose();
	await vi.advanceTimersByTimeAsync(1000);
	expect(receipt.textContent).toBe("0");
});

// Catches: a reused touch ID causes a real mouse click to be swallowed.
it("accepts a new physical mouse gesture that reuses a recovered touch ID", async () => {
	await press(7);
	await vi.advanceTimersByTimeAsync(250);
	pointer("pointerdown", 7, { pointerType: "mouse" });
	pointer("pointerup", 7, { pointerType: "mouse" });
	pointer("click", 7);
	expect(receipt.textContent).toBe("2");
});

// Catches: a missing pointerup leaves a phantom finger after the page returns.
it.each(["blur", "touchcancel"])("permits a fresh contact after %s abandoned the previous contact", async (reason) => {
	pointer("pointerdown", 41);
	if (reason === "blur") window.dispatchEvent(new Event("blur"));
	else document.dispatchEvent(new Event("touchcancel"));
	await press(42);
	await vi.advanceTimersByTimeAsync(250);
	expect(receipt.textContent).toBe("1");
});

// Catches: ID-free accessibility activation is mistaken for a late touch click.
it("passes a trusted ID-free assistive click even with a nonzero detail", async () => {
	await press();
	await vi.advanceTimersByTimeAsync(250);
	pointer("click", -1, { pointerType: "", detail: 1 });
	expect(receipt.textContent).toBe("2");
});

// Catches: memory bounds are enforced by evicting safety records and duplicating Kill.
it("fails closed rather than expiring an outstanding late-click record when retention is full", async () => {
	for (let id = 1; id <= 64; id++) {
		await press(id);
		await vi.advanceTimersByTimeAsync(250);
	}
	await press(65);
	await vi.advanceTimersByTimeAsync(250);
	expect(receipt.textContent).toBe("64");
	pointer("click", 1);
	expect(receipt.textContent).toBe("64");
	await press(66);
	await vi.advanceTimersByTimeAsync(250);
	expect(receipt.textContent).toBe("65");
});

// F1: a second down inside the recovery wait must not erase the first completed action.
it("settles a released contact before a rapid next press and still deduplicates both", async () => {
	const first = button.cloneNode(true) as HTMLButtonElement;
	button.replaceWith(first);
	button = first;
	const second = document.createElement("button");
	second.type = "button";
	document.body.append(second);
	const commands: string[] = [];
	for (const [target, label] of [
		[first, "A"],
		[second, "B"],
	] as const)
		target.addEventListener("click", () => {
			commands.push(label);
			receipt.textContent = commands.join(",");
		});
	vi.mocked(document.elementFromPoint).mockImplementation((x) => (x < 200 ? first : second));
	pointer("pointerdown", 11);
	await vi.advanceTimersByTimeAsync(100);
	pointer("pointerup", 11);
	await vi.advanceTimersByTimeAsync(100);
	pointer("pointerdown", 12, { clientX: 260 }, second);
	await vi.advanceTimersByTimeAsync(100);
	pointer("pointerup", 12, { clientX: 260 }, second);
	await vi.advanceTimersByTimeAsync(250);
	pointer("click", 12, { clientX: 260 }, second);
	pointer("click", 11);
	expect(receipt.textContent).toBe("A,B");
});

// F2: a stable Yes node must not recover consent for a replacement question.
it("keeps unbound Yes and No native-only when the question changes during the wait", async () => {
	const [prompt, setPrompt] = createSignal<ChoicePrompt>({
		dialog_id: "fixture-question-a",
		title: "Recorded permission request",
		options: [{ key: "1", label: "Allow recorded action", highlighted: true, destructive: false }],
	});
	registerTauriCommand("answer_yes_no", (args) => {
		receipt.textContent = JSON.stringify(args);
		return null;
	});
	const host = document.createElement("div");
	document.body.append(host);
	const unmount = render(
		() =>
			createComponent(TerminalKeybar, {
				sessionId: "fixture-session",
				awaitingInput: true,
				get choicePrompt() {
					return prompt();
				},
			}),
		host,
	);
	try {
		for (const [label, id] of [
			["Yes", 71],
			["No", 72],
		] as const) {
			receipt.textContent = "0";
			const answer = [...host.querySelectorAll("button")].find((node) => node.textContent === label)!;
			hit = answer;
			pointer("pointerdown", id, {}, answer);
			await vi.advanceTimersByTimeAsync(100);
			pointer("pointerup", id, {}, answer);
			setPrompt({ ...prompt(), dialog_id: "fixture-question-" + id });
			await vi.advanceTimersByTimeAsync(250);
			expect(receipt.textContent, label + " must not be synthesized").toBe("0");
		}
		const yes = [...host.querySelectorAll("button")].find((node) => node.textContent === "Yes")!;
		yes.click();
		await vi.advanceTimersByTimeAsync(0);
		expect(receipt.textContent).toBe('{"sessionId":"fixture-session","yes":true}');
	} finally {
		unmount();
	}
});
