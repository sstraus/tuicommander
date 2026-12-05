import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { beforeEach, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("../../invoke", () => ({ invoke: h.invoke }));
vi.mock("../../hooks/useSmartPrompts", () => ({
	useSmartPrompts: () => ({ executeSmartPrompt: vi.fn(), canExecute: () => ({ ok: true }) }),
}));
vi.mock("../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), info: vi.fn(), warn: vi.fn(), error: vi.fn() },
}));
vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));

import { BranchesTab } from "../../components/GitPanel/BranchesTab";
import { HistoryTab } from "../../components/GitPanel/HistoryTab";
import { LogTab } from "../../components/GitPanel/LogTab";
import { StashesTab } from "../../components/GitPanel/StashesTab";

beforeEach(() => h.invoke.mockReset());

const failOnly = (cmd: string) =>
	h.invoke.mockImplementation((c: string) =>
		c === cmd ? Promise.reject(new Error("index.lock exists")) : Promise.resolve([]),
	);

const commits = (n: number) =>
	Array.from({ length: n }, (_, i) => ({
		hash: `hash${i}`,
		subject: `Commit ${i}`,
		author_name: "T",
		author_date: "2026-10-24T12:00:00Z",
		parents: [],
		refs: [],
	}));

it("catches a failed stash list rendered as the 'No stashes' empty state", async () => {
	failOnly("get_stash_list");
	render(() => <StashesTab repoPath="/repo" />);
	expect(await screen.findByRole("alert")).toHaveTextContent("index.lock exists");
	expect(screen.queryByText("No stashes")).not.toBeInTheDocument();
});

it("catches a failed branch list rendered as the 'No branches' empty state", async () => {
	failOnly("get_branches_detail");
	render(() => <BranchesTab repoPath="/repo" />);
	expect(await screen.findByRole("alert")).toHaveTextContent("index.lock exists");
	expect(screen.queryByText("No branches")).not.toBeInTheDocument();
});

it("catches a failed commit log rendered as the 'No commits' empty state", async () => {
	failOnly("get_commit_log");
	render(() => <LogTab repoPath="/repo" onOpenDiff={vi.fn()} />);
	expect(await screen.findByRole("alert")).toHaveTextContent("index.lock exists");
	expect(screen.queryByText("No commits")).not.toBeInTheDocument();
});

it("catches a failed file history rendered as 'No history found'", async () => {
	failOnly("get_file_history");
	render(() => <HistoryTab repoPath="/repo" filePath="a.ts" onOpenDiff={() => {}} />);
	expect(await screen.findByRole("alert")).toHaveTextContent("index.lock exists");
});

it("catches a failed 'Load more' ending pagination for good", async () => {
	let fail = true;
	h.invoke.mockImplementation((cmd: string, args: { after?: string }) => {
		if (cmd !== "get_commit_log") return Promise.resolve([]);
		if (!args.after) return Promise.resolve(commits(50));
		if (fail) return Promise.reject("transient");
		return Promise.resolve(commits(3));
	});
	render(() => <LogTab repoPath="/repo" onOpenDiff={vi.fn()} />);
	fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
	await waitFor(() => expect(screen.getByRole("button", { name: "Load more" })).not.toBeDisabled());
	fail = false;
	fireEvent.click(screen.getByRole("button", { name: "Load more" }));
	await waitFor(() => expect(h.invoke.mock.calls.filter((c) => c[1]?.after).length).toBe(2));
});

it("catches a slow branch list from the previous repo overwriting the current repo", async () => {
	const branch = (name: string) => ({
		name,
		is_current: false,
		is_remote: false,
		is_main: false,
		ahead: 0,
		behind: 0,
		upstream: null,
		last_commit_date: new Date().toISOString(),
		last_commit_message: "m",
		last_commit_author: "a",
		base_ahead: 0,
		base_behind: 0,
		base_branch: "main",
	});
	let releaseA: (v: unknown) => void = () => {};
	h.invoke.mockImplementation((cmd: string, args: { path: string }) => {
		if (cmd === "get_branches_detail")
			return args.path === "/a" ? new Promise((r) => (releaseA = r)) : Promise.resolve([branch("from-b")]);
		return Promise.resolve([]);
	});
	const [repo, setRepo] = createSignal("/a");
	render(() => <BranchesTab repoPath={repo()} />);
	setRepo("/b");
	await screen.findByText("from-b");
	releaseA([branch("from-a")]);
	await new Promise((r) => setTimeout(r, 0));
	expect(screen.queryByText("from-a")).not.toBeInTheDocument();
});
