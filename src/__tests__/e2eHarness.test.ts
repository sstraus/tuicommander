import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

let directory: string;
beforeEach(() => {
	directory = mkdtempSync(join(tmpdir(), "e2e-oracles-"));
});
afterEach(() => {
	rmSync(directory, { recursive: true, force: true });
});

const run = (script: string, args: string[] = [], env: Record<string, string> = {}) =>
	spawnSync(process.execPath, [script, ...args], {
		encoding: "utf8",
		timeout: 10_000,
		env: { ...process.env, WF_E2E_SOCKET: join(directory, "unused.sock"), ...env },
	});
const row = (agent = "ego", task = "mail") => ({ agent, task, ok: true, discovery: 1, tool_calls: 2, errors: 0 });

// Catches: dropping the failed task/agent (or every run) makes the comparison green.
describe("discovery report completeness", () => {
	it("accepts matching non-empty reports", () => {
		const paths = [join(directory, "baseline.json"), join(directory, "candidate.json")];
		for (const path of paths) writeFileSync(path, JSON.stringify({ runs: [row()] }));
		const result = run("e2e/discovery/compare.mjs", paths);
		expect(result.error).toBeUndefined();
		expect(result.status).toBe(0);
		expect(result.stdout).toContain("PASS:");
	});
	it.each([
		[[], [row()], "baseline has no runs"],
		[[row()], [], "candidate has no runs"],
		[[row(), row("ego", "output")], [row()], "ego/output: missing runs"],
		[[row(), row("claude")], [row()], "claude/mail: missing runs"],
	])("rejects incomplete comparison %#", (baseline, candidate, diagnostic) => {
		const paths = [join(directory, "baseline.json"), join(directory, "candidate.json")];
		writeFileSync(paths[0], JSON.stringify({ runs: baseline }));
		writeFileSync(paths[1], JSON.stringify({ runs: candidate }));
		const result = run("e2e/discovery/compare.mjs", paths);
		expect(result.error).toBeUndefined();
		expect(result.status).toBe(1);
		expect(result.stdout).toContain(diagnostic);
	});
});

// Catches: a misspelled selector or zero repetitions returns a zero-work PASS.
describe("E2E runner selection", () => {
	it.each(["e2e/discovery/run.mjs", "e2e/workflows/run.mjs"])(
		"rejects unmatched selectors before connecting: %s",
		(script) => {
			const result = run(script, ["no-such-scenario"]);
			expect(result.error).toBeUndefined();
			expect(result.status).toBe(2);
			expect(result.stderr).toContain("invalid");
			expect(result.stderr).not.toContain("no agent-test instance");
		},
	);
	it.each([
		["e2e/discovery/run.mjs", "DISCOVERY_E2E_REPS"],
		["e2e/workflows/run.mjs", "WORKFLOW_E2E_REPS"],
	])("rejects non-positive repetitions before connecting: %s", (script, variable) => {
		const result = run(script, [], { [variable]: "0" });
		expect(result.error).toBeUndefined();
		expect(result.status).toBe(2);
		expect(result.stderr).toContain("repetitions");
	});
});
