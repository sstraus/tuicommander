import { describe, expect, it } from "vitest";
import { arrangeReviewAgents } from "./reviewAgentOptions";

const agent = (sessionId: string) => ({ sessionId, label: sessionId });

describe("arrangeReviewAgents", () => {
	// Catches: workers listed in tab order, indistinguishable from their coordinator, and
	// the agent that opened the file not named, so a review goes to the wrong agent.
	it("puts_each_worker_under_its_coordinator_and_names_the_opener", () => {
		const terminals = [
			{ sessionId: "w1", tuicSession: "t-w1", parentSession: "t-coord" },
			{ sessionId: "solo", tuicSession: "t-solo" },
			{ sessionId: "coord", tuicSession: "t-coord" },
			{ sessionId: "w2", tuicSession: "t-w2", parentSession: "t-coord" },
			{ sessionId: "deep", tuicSession: "t-deep", parentSession: "t-w2" },
			// Parent offered in another repository: stays top level.
			{ sessionId: "orphan", tuicSession: "t-orphan", parentSession: "t-elsewhere" },
		];
		const options = arrangeReviewAgents(
			["w1", "solo", "coord", "w2", "deep", "orphan"].map(agent),
			terminals,
			"t-w2",
			"opened this file",
		);
		expect(options.map((option) => option.label)).toEqual([
			"solo",
			"coord",
			"↳ w1",
			"↳ w2 · opened this file",
			"\u00a0\u00a0\u00a0↳ deep",
			"orphan",
		]);
	});

	// Catches: two agents naming each other as parent vanishing from the picker.
	it("keeps_agents_in_a_parent_cycle_selectable", () => {
		const options = arrangeReviewAgents(
			[agent("a"), agent("b")],
			[
				{ sessionId: "a", tuicSession: "t-a", parentSession: "t-b" },
				{ sessionId: "b", tuicSession: "t-b", parentSession: "t-a" },
			],
			undefined,
			"opened this file",
		);
		expect(options.map((option) => option.sessionId).toSorted()).toEqual(["a", "b"]);
	});
});
