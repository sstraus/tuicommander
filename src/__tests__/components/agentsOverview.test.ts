import { describe, expect, it } from "vitest";
import {
	type AgentInput,
	buildAgentsOverview,
	DELIVERED_TTL_MS,
	type PrInput,
	type WaitingInput,
} from "../../components/Sidebar/agentsOverview";
import { buildTerminalFamily } from "../../utils/terminalFamily";

const NOW = 10_000_000;

type TestAgent = AgentInput & { sessionId: string; tuicSession: string; parentSession: string | null };

function agent(id: string, overrides: Partial<TestAgent> = {}): TestAgent {
	return {
		id,
		name: id,
		repoPath: "/repo",
		repoName: "repo",
		branch: id,
		sessionId: id,
		tuicSession: `tuic-${id}`,
		parentSession: null,
		activity: "busy",
		intent: null,
		lastActivityAt: NOW - 60_000,
		unseen: false,
		deliveredAt: null,
		...overrides,
	};
}

function overviewFor(agents: TestAgent[], prs: PrInput[], waiting: WaitingInput[], now: number) {
	return buildAgentsOverview(agents, prs, waiting, now, buildTerminalFamily(agents).parentOf);
}

const pr = (branch: string, number: number): PrInput => ({
	repoPath: "/repo",
	repoName: "repo",
	branch,
	number,
	title: `PR ${number}`,
	reason: "ci-failed",
	ci: "failed",
	updatedAt: NOW - 1000,
	mine: false,
});

const ids = (rows: { agent: { id: string } }[]) => rows.map((row) => row.agent.id);

describe("buildAgentsOverview", () => {
	// Catches: a waiting worker stays inside its coordinator's group in the scrolling
	// Active block, where a long group can push it out of sight.
	it("lifts_a_waiting_worker_into_needs_you_and_out_of_its_group", () => {
		const overview = overviewFor(
			[
				agent("orc", { activity: "busy" }),
				agent("w-wait", { parentSession: "tuic-orc", activity: "question" }),
				agent("w-busy", { parentSession: "tuic-orc", activity: "busy" }),
			],
			[],
			[],
			NOW,
		);
		expect(overview.needsYou.map((item) => item.type === "agent" && item.row.agent.id)).toEqual(["w-wait"]);
		expect(ids(overview.active)).toEqual(["orc"]);
		expect(ids(overview.active[0].children)).toEqual(["w-busy"]);
		expect(overview.counts).toMatchObject({ needsYou: 1, working: 2, total: 3 });
		// Catches: a folded block summarising the wrong rows (the lifted waiting worker
		// counted as active, or a coordinator's workers left out).
		expect(overview.counts.needsYouKinds).toEqual({ questions: 1, reports: 0, checks: 0, prs: 0 });
		expect(overview.counts.activeStates).toEqual({ blocked: 0, working: 2, idle: 0 });
	});

	// Catches: an error worker left inside Active instead of lifted into Needs you;
	// the worker must retain its coordinator context and leave its group.
	it("lifts_error_workers_and_roots_into_needs_you", () => {
		const overview = overviewFor(
			[
				agent("solo-busy", { lastActivityAt: NOW - 600_000 }),
				agent("orc", { activity: "busy", lastActivityAt: NOW - 1000 }),
				agent("w-blocked", { parentSession: "orc", activity: "error", lastActivityAt: NOW - 120_000 }),
				agent("solo-blocked", { activity: "error", lastActivityAt: NOW - 60_000 }),
			],
			[],
			[],
			NOW,
		);
		expect(ids(overview.active)).toEqual(["solo-busy", "orc"]);
		expect(overview.needsYou.map((item) => item.type === "agent" && item.row.agent.id)).toEqual([
			"w-blocked",
			"solo-blocked",
		]);
		expect(overview.active[1].children).toEqual([]);
		expect(overview.active[1].waitingWorkers).toBe(1);
		expect(overview.needsYou[0]).toMatchObject({ row: { parentName: "orc" } });
	});

	it("does_not_show_a_coordinator_departing_while_a_worker_is_unfinished", () => {
		const receipt = { activity: "idle", deliveredAt: NOW - 1000 } as const;
		const overview = overviewFor(
			[
				agent("active-coordinator", receipt),
				agent("working-worker", { parentSession: "tuic-active-coordinator", activity: "busy" }),
				agent("waiting-coordinator", { ...receipt, unseen: true }),
				agent("waiting-worker", { parentSession: "tuic-waiting-coordinator", activity: "question" }),
				agent("finished-coordinator", receipt),
				agent("finished-worker", { ...receipt, parentSession: "tuic-finished-coordinator" }),
				agent("finished-solo", receipt),
			],
			[],
			[],
			NOW,
		);
		expect(overview.active.map((row) => [row.agent.id, row.state])).toEqual([
			["active-coordinator", "idle"],
			["waiting-coordinator", "idle"],
		]);
		expect(ids(overview.delivered).sort()).toEqual(["finished-coordinator", "finished-solo"]);
		expect(overview.active[1].waitingWorkers).toBe(1);
	});

	// Catches: a PR on an agent's branch listed twice (under the agent and in Needs you),
	// or a finished agent kept in Delivered after its lifetime.
	it("shows_an_agent_pr_once_and_expires_delivered_rows", () => {
		const overview = overviewFor(
			[
				agent("worker", { activity: "busy" }),
				agent("fresh", { activity: "completed", deliveredAt: NOW - 1000 }),
				agent("stale", { activity: "completed", deliveredAt: NOW - DELIVERED_TTL_MS }),
			],
			[pr("worker", 1), pr("orphan", 2)],
			[],
			NOW,
		);
		const worker = overview.active.find((row) => row.agent.id === "worker");
		expect(worker?.prs.map((p) => p.number)).toEqual([1]);
		expect(overview.needsYou.map((item) => item.type === "pr" && item.pr.number)).toEqual([2]);
		expect(ids(overview.delivered)).toEqual(["fresh"]);
		expect(overview.active.find((row) => row.agent.id === "stale")?.state).toBe("idle");
	});

	// Catches: every PR of a busy repository listed in Needs you (the GitHub panel already
	// lists them), a summary whose counts or oldest age are wrong, or repositories ordered by
	// age alone so a PR waiting on your review sinks under your own PR waiting on others.
	it("summarises_each_repository_by_its_most_urgent_pr_ranked_by_who_must_act", () => {
		const repoPr = (repo: string, number: number, reason: PrInput["reason"], age: number, mine = false): PrInput => ({
			...pr(`${repo}-${number}`, number),
			repoPath: `/${repo}`,
			repoName: repo,
			reason,
			mine,
			updatedAt: NOW - age,
		});
		const prs = [
			// "own": oldest of all, but every PR is yours and waits on others.
			repoPr("own", 1, "review-required", 900, true),
			repoPr("own", 2, "review-required", 800, true),
			// "busy": a conflict on your PR beats an older teammate conflict; one review for you.
			repoPr("busy", 10, "conflict", 700),
			repoPr("busy", 11, "conflict", 100, true),
			repoPr("busy", 12, "review-required", 50),
			repoPr("busy", 13, "ci-failed", 600),
			// "solo": one PR keeps today's single row.
			repoPr("solo", 20, "ci-failed", 300, true),
		];
		const items = overviewFor([], prs, [], NOW).needsYou;
		expect(
			items.map((item) =>
				item.type === "pr-repo"
					? `${item.top.repoName}#${item.top.number}+${item.others}`
					: item.type === "pr"
						? `${item.pr.repoName}#${item.pr.number}`
						: null,
			),
		).toEqual(["busy#12+3", "solo#20", "own#1+1"]);
		const busy = items[0];
		if (busy.type !== "pr-repo") throw new Error("busy is a summary");
		expect(busy.reasons).toEqual([
			{ reason: "review-required", count: 1 },
			{ reason: "conflict", count: 2 },
			{ reason: "ci-failed", count: 1 },
		]);
		expect(busy.oldestAt).toBe(NOW - 700);
		const overview = overviewFor([], prs, [], NOW);
		expect(overview.counts).toMatchObject({ needsYou: 7, prs: 7 });
	});
});
