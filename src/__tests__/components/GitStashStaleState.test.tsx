import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { beforeEach, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("../../invoke", () => ({ invoke: h.invoke }));
vi.mock("../../hooks/useSmartPrompts", () => ({
	useSmartPrompts: () => ({ executeSmartPrompt: vi.fn(), canExecute: () => ({ ok: true }) }),
}));

import { StashesTab } from "../../components/GitPanel/StashesTab";

const entry = (message: string, hash: string) => ({ index: 0, ref_name: "stash@{0}", message, hash });

beforeEach(() => h.invoke.mockReset());

it("catches a stash@{0} row that keeps showing the diff of the stash that was dropped", async () => {
	let list = [entry("old", "aaa")];
	h.invoke.mockImplementation(async (cmd: string) => {
		if (cmd === "get_stash_list") return list;
		if (cmd === "git_stash_show") return list[0].hash === "aaa" ? "+old-diff" : "+new-diff";
		if (cmd === "git_stash_drop") {
			list = [entry("new", "bbb")];
			return undefined;
		}
		return undefined;
	});
	render(() => <StashesTab repoPath="/repo" />);
	fireEvent.click(await screen.findByRole("button", { name: /Show diff/ }));
	expect(await screen.findByText("+old-diff")).toBeInTheDocument();
	fireEvent.click(screen.getByRole("button", { name: "Drop" }));
	fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: /Drop|Confirm|OK/ }));
	await screen.findByText("new");
	expect(screen.queryByText("+old-diff")).not.toBeInTheDocument();
	fireEvent.click(screen.getByRole("button", { name: /Show diff/ }));
	expect(await screen.findByText("+new-diff")).toBeInTheDocument();
});

it("catches a slow list response from the previous repo overwriting the current repo", async () => {
	let releaseA: (v: unknown) => void = () => {};
	h.invoke.mockImplementation((cmd: string, args: { path: string }) => {
		if (cmd !== "get_stash_list") return Promise.resolve(undefined);
		if (args.path === "/a") return new Promise((r) => (releaseA = r));
		return Promise.resolve([entry("from-b", "bbb")]);
	});
	const [repo, setRepo] = createSignal("/a");
	render(() => <StashesTab repoPath={repo()} />);
	setRepo("/b");
	await screen.findByText("from-b");
	releaseA([entry("from-a", "aaa")]);
	await new Promise((r) => setTimeout(r, 0));
	expect(screen.queryByText("from-a")).not.toBeInTheDocument();
	expect(screen.getByText("from-b")).toBeInTheDocument();
});
