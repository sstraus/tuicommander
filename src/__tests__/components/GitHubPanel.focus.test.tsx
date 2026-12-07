import { render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import type { BranchPrStatus } from "../../types";

const PRS: BranchPrStatus[] = [
	{ number: 101, title: "Clean PR", branch: "feat/clean", state: "OPEN", conflict_state: null },
	{ number: 102, title: "Conflicting PR", branch: "feat/conflict", state: "OPEN", conflict_state: "conflicting" },
] as unknown as BranchPrStatus[];

vi.mock("../../stores/github", () => ({
	githubStore: {
		state: { viewerLogin: null, issuesLoading: false, circuitBreakerOpen: false },
		getRepoIssues: () => [],
		pollIssues: vi.fn(),
		pollRepo: vi.fn(),
		setIssueFilter: vi.fn(),
	},
}));
// Conflicting PRs are hidden by the user's setting.
vi.mock("../../stores/settings", () => ({
	settingsStore: {
		state: { issueFilter: "disabled", prHideDrafts: false, prHideConflicting: true, prHideCiFailing: false },
	},
}));
vi.mock("../../stores/repositories", () => ({
	repositoriesStore: {
		get: () => undefined,
		workspaceIdOnBranch: () => null,
		state: { repositories: {}, repoOrder: [] },
	},
}));
vi.mock("../../stores/repoSettings", () => ({
	repoSettingsStore: { getEffective: () => undefined, getOrCreate: vi.fn(), update: vi.fn() },
}));
vi.mock("../../stores/repoDefaults", () => ({ repoDefaultsStore: { state: { prMergeStrategy: "merge" } } }));
vi.mock("../../stores/mdTabs", () => ({ mdTabsStore: { addGithubOps: vi.fn(), addPrDiff: vi.fn() } }));
vi.mock("../../components/PrDetailPopover/PrDetailContent", () => ({
	PrDetailContent: () => <div data-testid="pr-detail" />,
}));
vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));

import { GitHubPanel } from "../../components/Sidebar/GitHubPanel";
import { uiStore } from "../../stores/ui";

const props = { prs: PRS, allPrs: PRS, repoPath: "/repo", onClose: vi.fn(), onCheckout: vi.fn() };
const item = (branch: string) => document.querySelector(`[data-gh-pr="${branch}"]`);

describe("GitHubPanel focus", () => {
	afterEach(() => {
		uiStore.setGithubSectionCollapsed("prs", false);
		document.body.innerHTML = "";
		uiStore._testCancelPendingSave();
	});

	// Catches: a PR opened from the Agents section lands in a collapsed section, stays
	// folded, or is filtered out by a hide setting, so the click shows nothing.
	it("opens_the_section_and_expands_the_focused_pr_even_when_a_hide_setting_matches", () => {
		uiStore.setGithubSectionCollapsed("prs", true);
		render(() => <GitHubPanel {...props} focus={{ branch: "feat/conflict" }} />);
		expect(uiStore.getGithubSectionCollapsed("prs")).toBe(false);
		expect(item("feat/conflict")?.className).toContain("ghItemExpanded");
		expect(item("feat/conflict")?.querySelector("[data-testid='pr-detail']")).not.toBeNull();
		expect(item("feat/clean")?.className).not.toContain("ghItemExpanded");
	});

	// Catches: the hide setting stops applying to every PR once the bypass exists.
	it("keeps_hiding_conflicting_prs_without_a_focus", () => {
		render(() => <GitHubPanel {...props} />);
		expect(item("feat/clean")).not.toBeNull();
		expect(item("feat/conflict")).toBeNull();
	});
});
