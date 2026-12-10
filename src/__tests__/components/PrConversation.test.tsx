import { fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockInvoke } from "../mocks/tauri";
import "../mocks/tauri";
import { PrComposer } from "../../components/GitPanel/PrComposer";
import { PrConversation } from "../../components/GitPanel/PrConversation";
import { type ConversationView, pendingCommands } from "../../components/GitPanel/prConversationView";
import type { WorkItemPreview } from "../../components/shared/WorkItemPreview";
import type { WorkItemCommentEntry, WorkItemDetail } from "../../types/work-items.gen";

const user = (name: string, bot = false) => ({ id: name, name, bot, avatarUrl: null });
const normal = (id: string, name: string, body: string, createdAt: string, bot = false): WorkItemCommentEntry => ({
	kind: "normal",
	value: { id, author: user(name, bot), body, createdAt, url: null },
});

function preview(entries: WorkItemCommentEntry[], reload = vi.fn()): WorkItemPreview {
	const detail = { comments: { entries, nextCursor: null } } as unknown as WorkItemDetail;
	return {
		result: () => ({ detail }),
		loading: () => false,
		load: () => {},
		reload,
		offers: () => true,
		act: vi.fn(),
	};
}

const now = Date.now();
const at = (minutesAgo: number) => new Date(now - minutesAgo * 60_000).toISOString();

const view: ConversationView = {
	bots: ["reviewer"],
	commands: [
		{ bot: "reviewer", command: "@reviewer full review", description: "Review all files again" },
		{ bot: "reviewer", command: "@reviewer resolve", description: "Resolve all its threads" },
	],
	addressed: [
		{ commentId: "2", bot: "reviewer", author: "me", createdAt: at(30) },
		{ commentId: "4", bot: "reviewer", author: "me", createdAt: at(1) },
	],
	replies: [{ replyId: "3", commandId: "2", matched: "order", asks: true }],
};

describe("PR tab conversational bots", () => {
	afterEach(() => {
		mockInvoke.mockReset();
		vi.useRealTimers();
	});

	// Catches: an old unanswered command polling forever, or an answered one still shown as waiting.
	it("waits only on the viewer's recent unanswered commands", () => {
		const pending = pendingCommands(
			{ ...view, addressed: [...view.addressed, { commentId: "9", bot: "reviewer", author: "me", createdAt: at(11) }] },
			"me",
			now,
		);
		expect(pending.map((p) => p.commentId)).toEqual(["4"]);
	});

	// Catches: a bot reply left in the flat list (not under its command), a time-order match not
	// labelled, or the 15 s re-read never running while a command waits.
	it("nests the bot reply under its command, shows the pending row and re-reads every 15 s", async () => {
		vi.useFakeTimers();
		const reload = vi.fn();
		const entries = [
			normal("2", "me", "@reviewer full review", at(30)),
			normal("3", "reviewer[bot]", "Should the tests go in tests/?", at(29), true),
			normal("4", "me", "@reviewer resolve", at(1)),
		];
		const { container, getByTestId } = render(() => (
			<PrConversation
				repoPath="/r"
				preview={preview(entries, reload)}
				view={view}
				viewer="me"
				newSince={null}
				onOpenAll={() => {}}
			/>
		));
		const command = container.querySelector('[data-comment-id="2"]');
		expect(command?.querySelector('[data-testid="bot-replies"]')?.textContent).toContain("asks you");
		expect(command?.textContent).toContain("Grouped: same bot");
		expect(container.querySelector('[data-comment-id="3"]')).toBeNull();
		expect(getByTestId("bot-pending").textContent).toContain("@reviewer");
		await vi.advanceTimersByTimeAsync(15_000);
		expect(reload).toHaveBeenCalledTimes(1);
	});

	// Catches: a picked command sent at once, or the bot's help text rendered as markup.
	it("fills the composer from a completion without sending", () => {
		const p = preview([]);
		const { getByRole, getByTestId } = render(() => <PrComposer repoPath="/r" prNumber={9} preview={p} view={view} />);
		const box = getByRole("textbox") as HTMLTextAreaElement;
		fireEvent.input(box, { target: { value: "thanks @reviewer r" } });
		const list = getByTestId("command-completions");
		expect(list.textContent).toContain("Resolve all its threads");
		fireEvent.click(getByRole("button", { name: /@reviewer resolve/ }));
		expect(box.value).toBe("thanks @reviewer resolve ");
		expect(p.act).not.toHaveBeenCalled();
	});

	// Catches: a ticked bot checkbox written without the body the user saw (no concurrency guard).
	it("sends the shown body and the line when a bot checkbox is clicked", async () => {
		mockInvoke.mockResolvedValueOnce("- [x] Generate tests");
		const body = "Extra actions:\n- [ ] Generate tests";
		const entries = [normal("7", "reviewer[bot]", body, at(5), true)];
		const { container } = render(() => (
			<PrConversation
				repoPath="/r"
				preview={preview(entries)}
				view={null}
				viewer="me"
				newSince={null}
				onOpenAll={() => {}}
			/>
		));
		(container.querySelector('[data-testid="bot-card"]') as HTMLDetailsElement).open = true;
		const box = container.querySelector('input[type="checkbox"]') as HTMLInputElement;
		fireEvent.click(box);
		expect(mockInvoke).toHaveBeenCalledWith("toggle_pr_comment_checkbox", {
			toggle: { repoPath: "/r", commentId: "7", expectedBody: body, line: 1 },
		});
	});
});
