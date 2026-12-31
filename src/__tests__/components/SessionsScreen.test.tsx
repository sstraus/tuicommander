import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { SessionsScreen } from "../../mobile/screens/SessionsScreen";
import type { SessionInfo } from "../../mobile/useSessions";

vi.mock("../../mobile/components/BotsGroup", () => ({ BotsGroup: () => null }));

afterEach(cleanup);

function session(id: string, name: string): SessionInfo {
	return {
		session_id: id,
		display_name: name,
		cwd: "/recorded",
		worktree_path: null,
		worktree_branch: null,
		state: { activity: "busy", awaiting_input: false, rate_limited: false, last_activity_ms: 1_000 },
	};
}

// Catches: fresh row wrappers cancel an in-progress press; positional keys move a held button to another session.
it("keeps session buttons connected through state pushes, reorder and nesting", () => {
	const alpha = session("alpha", "Alpha");
	const beta = session("beta", "Beta");
	const [sessions, setSessions] = createSignal([alpha, beta]);
	const [opened, setOpened] = createSignal("");
	render(() => (
		<>
			<SessionsScreen
				sessions={sessions()}
				loading={false}
				refreshing={false}
				error={null}
				onRefresh={() => {}}
				onSelectSession={setOpened}
			/>
			<output aria-label="Opened session">{opened()}</output>
		</>
	));
	const openAlpha = screen.getByRole("button", { name: "Open session Alpha" });
	const killAlpha = screen.getByRole("button", { name: "Kill session Alpha" });
	const openBeta = screen.getByRole("button", { name: "Open session Beta" });

	setSessions([{ ...alpha, state: { ...alpha.state!, last_activity_ms: 1_001 } }, beta]);
	expect(screen.getByRole("button", { name: "Open session Alpha" })).toBe(openAlpha);
	expect(screen.getByRole("button", { name: "Kill session Alpha" })).toBe(killAlpha);
	expect(screen.getByRole("button", { name: "Open session Beta" })).toBe(openBeta);
	expect(openAlpha.isConnected).toBe(true);

	setSessions([beta, { ...sessions()[0], parent_session: "beta" }]);
	expect(
		screen.getAllByRole("button", { name: /^Open session / }).map((node) => node.getAttribute("aria-label")),
	).toEqual(["Open session Beta", "Open session Alpha"]);
	expect(screen.getByRole("button", { name: "Open session Alpha" })).toBe(openAlpha);
	expect(screen.getByRole("button", { name: "Kill session Alpha" })).toBe(killAlpha);
	expect(openAlpha.closest('[data-testid="subagent-row"]')).not.toBeNull();
	fireEvent.click(openAlpha);
	expect(screen.getByLabelText("Opened session").textContent).toBe("alpha");

	setSessions([sessions()[1]]);
	expect(openBeta.isConnected).toBe(false);
	expect(screen.getByRole("button", { name: "Open session Alpha" })).toBe(openAlpha);
	expect(openAlpha.isConnected).toBe(true);
});
