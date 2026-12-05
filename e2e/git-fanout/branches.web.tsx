import { execFileSync } from "node:child_process";
import { render } from "solid-js/web";
import { expect, test, vi } from "vitest";
import { BranchesTab } from "../../src/components/GitPanel/BranchesTab";
import { createRevisionCoalescer } from "../../src/hooks/revisionCoalescer";
import { repositoriesStore } from "../../src/stores/repositories";
import { isTauri, subscribeEvents } from "../../src/transport";
import type { RepoChangeKind } from "../../src/types";

interface HelperCounts {
	requests: number;
	loader_attempts: number;
	completed: number;
}

interface Counts {
	branch_details: HelperCounts;
	merged_branches: HelperCounts;
	recent_completed: number;
}

function counts(requests: number, loaderAttempts: number, completed = requests, recent = requests): Counts {
	const helper = { requests, loader_attempts: loaderAttempts, completed };
	return { branch_details: helper, merged_branches: helper, recent_completed: recent };
}

function delta(after: Counts, before: Counts): Counts {
	const subtract = (end: HelperCounts, start: HelperCounts) => ({
		requests: end.requests - start.requests,
		loader_attempts: end.loader_attempts - start.loader_attempts,
		completed: end.completed - start.completed,
	});
	return {
		branch_details: subtract(after.branch_details, before.branch_details),
		merged_branches: subtract(after.merged_branches, before.merged_branches),
		recent_completed: after.recent_completed - before.recent_completed,
	};
}

async function fixtureRequest(path: string, method = "GET", timeoutMs = 5_000): Promise<Response> {
	const response = await fetch(new URL(path, window.location.origin), {
		method,
		signal: AbortSignal.timeout(timeoutMs),
	});
	expect(response.ok).toBe(true);
	return response;
}

async function snapshot(): Promise<Counts> {
	return (await fixtureRequest("/fixture/counts")).json();
}

async function expectPhase(label: string, before: Counts, expected: Counts): Promise<Counts> {
	const after = await vi.waitFor(async () => {
		const current = await snapshot();
		expect(delta(current, before)).toEqual(expected);
		return current;
	}, { timeout: 7_000 });
	process.stdout.write(`${label}: ${JSON.stringify(delta(after, before))}\n`);
	return after;
}

// Catches: a real GitState event leaves mounted branch rows stale, overlapping
// loopback HTTP reads cause duplicate loads, or mounted reads reload primed values.
test("refreshes mounted branches via SSE and measures cache loads for loopback HTTP reads", async () => {
	const repoPath = process.env.TUIC_GIT_FANOUT_REPO;
	if (!repoPath) throw new Error("Missing the disposable Git repository");
	expect(isTauri()).toBe(false);
	expect(typeof EventSource).toBe("function");

	const mounts: HTMLElement[] = [];
	const disposers: (() => void)[] = [];
	const addReader = () => {
		const mount = document.createElement("div");
		document.body.append(mount);
		mounts.push(mount);
		disposers.push(render(() => <BranchesTab repoPath={repoPath} />, mount));
	};
	const expectRows = (branch: string) => vi.waitFor(() => {
		for (const mount of mounts) expect(mount.textContent).toContain(branch);
	}, { timeout: 7_000 });

	const coalescer = createRevisionCoalescer(repositoriesStore.bumpGitRevision);
	let streamReady = false;
	let changes = 0;
	// Run only the revision leg of app startup. The explicit handoff lets us
	// prime the invalidated value after receiving SSE and before refreshing readers.
	const unsubscribe = await subscribeEvents(
		{
			"repo-changed": (payload) => {
				const change = payload as { repo_path: string; kind: RepoChangeKind };
				if (change.repo_path === repoPath && change.kind === "git-state") changes++;
			},
		},
		{ onResync: (reason) => { streamReady = reason === "connect"; } },
	);
	const receiveChange = async (branch: string, eventNumber: number) => {
		expect(changes).toBe(eventNumber - 1);
		for (const mount of mounts) expect(mount.textContent).not.toContain(branch);
		execFileSync("git", ["-C", repoPath, "branch", branch], { timeout: 5_000 });
		await vi.waitFor(() => expect(changes).toBe(eventNumber), { timeout: 7_000 });
	};
	const refreshReaders = () => coalescer.bump(repoPath, true);
	const helperRoutes = ["/repo/branches-detail", "/repo/branches/merged"];
	const readHelpers = () => helperRoutes.map(async (route) => {
		const query = new URLSearchParams({ path: repoPath });
		const response = await fixtureRequest(`${route}?${query}`, "GET", 12_000);
		await response.arrayBuffer();
	});

	try {
		await vi.waitFor(() => expect(streamReady).toBe(true), { timeout: 5_000 });
		const empty = await snapshot();
		expect(empty).toEqual(counts(0, 0));

		addReader();
		const initial = await expectPhase("initial reader", empty, counts(1, 1));
		await expectRows("main");

		await receiveChange("fanout-cold", 1);
		refreshReaders();
		const cold = await expectPhase("cold", initial, counts(1, 1));
		await expectRows("fanout-cold");

		addReader();
		addReader();
		const mounted = await expectPhase("two additional same-realm mounts", cold, counts(1, 0));
		await expectRows("fanout-cold");

		await receiveChange("fanout-overlap", 2);
		// The two request pairs go straight to Axum. The mounted tabs refresh
		// separately through the production transport, which coalesces their GETs.
		let overlap: Promise<PromiseSettledResult<void>[]>;
		try {
			await fixtureRequest("/fixture/loaders?hold", "POST");
			overlap = Promise.allSettled([...readHelpers(), ...readHelpers()]);
			// These counters measure route arrivals and loader starts.
			await expectPhase("loopback overlap with loaders held", mounted, counts(2, 1, 0, 0));
		} finally {
			await fixtureRequest("/fixture/loaders?release", "POST");
		}
		for (const result of await overlap) {
			if (result.status === "rejected") throw result.reason;
		}
		const overlapped = await expectPhase("loopback overlap completed", mounted, counts(2, 1, 2, 0));
		refreshReaders();
		const afterOverlapRefresh = await expectPhase("mounted refresh after overlap", overlapped, counts(1, 0));
		await expectRows("fanout-overlap");

		await receiveChange("fanout-warm", 3);
		await Promise.all(readHelpers());
		const primed = await expectPhase("explicit loopback prime", afterOverlapRefresh, counts(1, 1, 1, 0));
		refreshReaders();
		await expectPhase("warm mounted refresh", primed, counts(1, 0));
		await expectRows("fanout-warm");
		expect(changes).toBe(3);
	} finally {
		unsubscribe();
		coalescer.dispose();
		for (const dispose of disposers) dispose();
		for (const mount of mounts) mount.remove();
	}
}, 45_000);
