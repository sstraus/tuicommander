// @vitest-environment jsdom
// jsdom, as the sanitizer's own tests use: happy-dom's NodeIterator is too
// incomplete for DOMPurify, so it would report markup a real engine removes.
/**
 * The ACP v2 permission card: a plain-text title, a Markdown description and
 * the subject the permission is for.
 *
 * Everything on the card except the buttons is text the agent wrote. The
 * shapes below are the ones ego 0.4.21 serialises (`permission_request_v2` and
 * the sandbox `request_v2`), with hostile text put where the agent's goes.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Interactions } from "../../components/AIChatPanel/Interactions";
import type { AcpPendingInteraction } from "../../types/acp";

const SESSION = "01932d5e-0000-7000-8000-0000000000aa";
const OPTIONS = [
	{ optionId: "sandbox-session", name: "Allow for this session", kind: "allow_always" as const },
	{ optionId: "sandbox-deny", name: "Deny", kind: "reject_once" as const },
];

function card(request: Record<string, unknown>) {
	const onPermission = vi.fn();
	const interaction = {
		kind: "permission",
		requestId: "req-1",
		sessionId: SESSION,
		request: { sessionId: SESSION, options: OPTIONS, ...request },
	} as AcpPendingInteraction;
	const view = render(() => (
		<Interactions
			interactions={() => [interaction]}
			onPermission={onPermission}
			onPermissionDismissed={vi.fn()}
			onElicitationAccepted={vi.fn()}
			onElicitationDeclined={vi.fn()}
			onElicitationCancelled={vi.fn()}
		/>
	));
	return { ...view, onPermission };
}

afterEach(cleanup);

describe("Interactions: ACP v2 permission", () => {
	it("draws the title as text and the description as sanitized Markdown", () => {
		const { container } = card({
			title: "The sandbox refused <b>a command</b> access to /etc/hosts.",
			description:
				'Allow it to **read** /etc/hosts?<img src="x" onerror="window.__pwned = 1"><script>window.__pwned = 1</script>',
		});

		// The title is plain text by the standard: its markup is shown, not run.
		expect(container.textContent).toContain("The sandbox refused <b>a command</b> access to /etc/hosts.");
		expect(container.querySelector("b")).toBeNull();

		// The description is Markdown, and only what the sanitizer lets through.
		expect(container.querySelector("strong")?.textContent).toBe("read");
		expect(container.querySelector("script")).toBeNull();
		expect(container.querySelector("[onerror]")).toBeNull();
		expect((window as { __pwned?: unknown }).__pwned).toBeUndefined();
	});

	it("focuses the requested card rather than the first pending card", () => {
		const requests: AcpPendingInteraction[] = ["first", "wanted"].map((id) => ({
			kind: "permission",
			requestId: id,
			sessionId: SESSION,
			request: { sessionId: SESSION, title: id, options: OPTIONS },
		}));
		render(() => (
			<Interactions
				interactions={() => requests}
				focusRequestId="wanted"
				onPermission={vi.fn()}
				onPermissionDismissed={vi.fn()}
				onElicitationAccepted={vi.fn()}
				onElicitationDeclined={vi.fn()}
				onElicitationCancelled={vi.fn()}
			/>
		));
		expect(document.activeElement?.textContent).toContain("wanted");
		expect(document.activeElement?.textContent).not.toContain("first");
	});

	it("shows the command and its working directory for a command subject", () => {
		const { container } = card({
			title: "The sandbox refused a command access to /etc/hosts.",
			subject: { type: "command", command: "cat /etc/hosts", cwd: "/work/repo" },
		});

		const subject = container.querySelector('[data-permission-subject="command"]');
		expect(subject?.querySelector("code")?.textContent).toBe("cat /etc/hosts");
		expect(subject?.textContent).toContain("/work/repo");
	});

	it("shows the tool call for a tool_call subject", () => {
		const { container } = card({
			title: "Allow this edit?",
			subject: { type: "tool_call", toolCall: { toolCallId: "item-7", title: "Edit: src/main.rs" } },
		});

		const subject = container.querySelector('[data-permission-subject="tool_call"]');
		expect(subject?.textContent).toBe("Edit: src/main.rs");
	});

	it("keeps the generic prompt answerable for a subject type it does not know", () => {
		const { container, onPermission } = card({
			title: "Allow the upload?",
			subject: { type: "_vendor/upload", bucket: "logs" },
		});

		expect(container.textContent).toContain("Allow the upload?");
		expect(container.querySelector("[data-permission-subject]")).toBeNull();
		[...container.querySelectorAll("button")].find((button) => button.textContent === "Deny")?.click();
		expect(onPermission).toHaveBeenCalledWith("req-1", "sandbox-deny");
	});
});
