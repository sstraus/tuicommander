import { render } from "@solidjs/testing-library";
import { expect, it, vi } from "vitest";
import { AgentsSection } from "../../components/Sidebar/AgentsSection";
import { type AgentInput, buildAgentsOverview } from "../../components/Sidebar/agentsOverview";

vi.mock("../../i18n", () => ({ t: (_key: string, fallback: string) => fallback }));
vi.mock("../../hooks/useWaitingItems", () => ({ revealWaitingItem: vi.fn() }));
vi.mock("../../stores/githubPanelOpeners", () => ({ githubPanelOpeners: {} }));
vi.mock("../../stores/needsYou", () => ({ waitingAge: () => "" }));
vi.mock("../../stores/terminals", () => ({ terminalsStore: { state: { activeId: null } } }));
vi.mock("../../stores/workflowApprovals", () => ({ workflowApprovals: {} }));
vi.mock("../../stores/workflowsUi", () => ({ workflowsUi: {} }));
vi.mock("../../utils/navigateToTerminal", () => ({ navigateToTerminal: vi.fn() }));
vi.mock("../../components/ui", () => ({ Button: () => null }));
vi.mock("../../stores/waitingItems", () => ({
	waitingItemsStore: { retain: () => () => {}, snapshot: () => null, failed: () => false },
	answerOutsideRequest: vi.fn(),
	isFabbricaId: () => false,
	openFabbricaConsole: vi.fn(),
}));
vi.mock("../../stores/repoSettings", () => ({
	repoSettingsStore: { get: (path: string) => (path === "/repo" ? { color: "#ff6b6b" } : undefined) },
}));
vi.mock("../../stores/repositories", () => ({
	resolveRepoPathFor: (path: string) => (path === "/worktree" ? "/repo" : path),
	repositoriesStore: { getGroupForRepo: (path: string) => (path === "/group" ? { color: "#123456" } : undefined) },
}));
vi.mock("../../stores/agentsSection", () => ({
	agentsSection: {
		overview: () => buildAgentsOverview(inputs, [], [], 1000),
		now: () => 1000,
		revealTick: () => 0,
		collapsed: () => false,
		height: () => null,
		isGroupCollapsed: () => false,
	},
}));

const inputs: AgentInput[] = ["/repo", "/worktree", "/group", "/plain", null].map((repoPath, index) => ({
	id: `agent-${index}`,
	name: `agent-${index}`,
	repoPath,
	repoName: `repo-${index}`,
	branch: "main",
	identities: [],
	parentSession: null,
	activity: "busy",
	intent: null,
	lastActivityAt: null,
	unseen: false,
	deliveredAt: null,
}));

it("catches grey agent repository names without colouring the branch or overriding uncoloured repositories", () => {
	// Happy DOM discards color-mix with CSS variables. Observe the actual style
	// assignment on each rendered label instead of its unsupported CSS parser.
	// Its style proxy binds methods to an underlying target, so compare the
	// bound method identity rather than comparing that target to the proxy.
	const setProperty = vi.spyOn(CSSStyleDeclaration.prototype, "setProperty");
	const { container } = render(() => <AgentsSection onShowPrDetail={() => {}} />);
	const colors = ["#ff6b6b", "#ff6b6b", "#123456", undefined, undefined];
	for (const [index, color] of colors.entries()) {
		const repo = [...container.querySelectorAll("span")].find((node) => node.textContent === `repo-${index}`);
		expect(repo, `repository label ${index}`).toBeDefined();
		const assignedColors = setProperty.mock.calls
			.filter(
				([property], call) =>
					property === "color" &&
					(setProperty.mock.contexts[call] as CSSStyleDeclaration | undefined)?.setProperty === repo?.style.setProperty,
			)
			.map(([, value]) => value);
		expect(assignedColors).toEqual(color ? [`color-mix(in oklab, ${color}, #000 var(--repo-text-shade, 0%))`] : []);
		expect(repo?.parentElement?.textContent).toBe(`repo-${index} · main`);
		expect(repo?.parentElement?.getAttribute("style")).toBeNull();
	}
	setProperty.mockRestore();
});
