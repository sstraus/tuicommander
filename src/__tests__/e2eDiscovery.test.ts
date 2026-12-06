import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it, vi } from "vitest";
// @ts-expect-error Node-only E2E modules have no TypeScript declarations.
import { fixture, TASKS } from "../../e2e/discovery/run.mjs";
// @ts-expect-error Node-only E2E modules have no TypeScript declarations.
import { disposeAll } from "../../e2e/workflows/cleanup.mjs";

const backend = vi.hoisted(() => ({
	path: "",
	failRename: false,
	printed: "",
	disposed: [] as string[],
}));
vi.mock("../../e2e/workflows/lib.mjs", () => ({
	ROOT: "unused",
	SOCKET: "unused.sock",
	makeBoundRepo: async () => ({
		path: backend.path,
		cleanup: () => backend.disposed.push("repo"),
	}),
	http: async (method: string) => {
		if (method === "GET") return { status: 200, body: { build: {} } };
		if (method === "DELETE") {
			backend.disposed.push("session");
			throw new Error("session delete failed");
		}
		return { status: 201, body: { session_id: "throwaway" } };
	},
	Mcp: class {
		async init() {}
		async close() {
			backend.disposed.push("mcp");
			throw new Error("mcp close failed");
		}
		async tool(_name: string, args: { action: string; input?: string }) {
			if (args.action === "rename" && backend.failRename) throw new Error("rename failed");
			if (args.action === "input") backend.printed = args.input?.slice(5) ?? "";
			if (args.action === "output") return backend.printed;
			return {};
		}
	},
	waitFor: async (_label: string, predicate: () => Promise<boolean>) => {
		if (!(await predicate())) throw new Error("secret not printed");
	},
}));

// Catches: the session name reveals the output answer, setup failure leaks resources,
// and either synchronous or asynchronous disposal errors skip older resources.
it("keeps discovery secrets private and disposes failed acquisitions in reverse order", async () => {
	backend.path = mkdtempSync(join(tmpdir(), "discovery-fixture-"));
	try {
		for (const failRename of [false, true]) {
			backend.failRename = failRename;
			backend.disposed = [];
			const cleanups: (() => unknown)[] = [];
			try {
				if (failRename) {
					await expect(fixture(cleanups)).rejects.toThrow("rename failed");
				} else {
					const f = await fixture(cleanups);
					expect(f.outputSecret).not.toBe(`SECRET-${f.r}-word`);
					expect(TASKS.output.prompt(f)).not.toContain(f.outputSecret);
					expect(await TASKS.output.check(f, `SECRET-${f.r}-word`)).toBe(false);
					expect(await TASKS.output.check(f, `prefix ${f.outputSecret}`)).toBe(false);
					expect(await TASKS.output.check(f, `${backend.printed}\n`)).toBe(true);
				}
			} finally {
				cleanups.push(() => {
					backend.disposed.push("sync");
					throw new Error("sync cleanup failed");
				});
				await expect(disposeAll(cleanups)).rejects.toMatchObject({
					errors: [
						expect.objectContaining({ message: "sync cleanup failed" }),
						expect.objectContaining({ message: "session delete failed" }),
						expect.objectContaining({ message: "mcp close failed" }),
					],
				});
				expect(backend.disposed).toEqual(["sync", "session", "mcp", "repo"]);
				expect(cleanups).toEqual([]);
			}
		}
	} finally {
		rmSync(backend.path, { recursive: true, force: true });
	}
});

vi.mock("../../e2e/workflows/scenarios.mjs", () => ({
	scenarios: {
		failingCleanup: async (ctx: { cleanup: (f: () => unknown) => void }) => {
			ctx.cleanup(() => backend.disposed.push("oldest"));
			ctx.cleanup(async () => {
				backend.disposed.push("async");
				throw new Error("async cleanup");
			});
			ctx.cleanup(() => {
				backend.disposed.push("sync");
				throw new Error("sync cleanup");
			});
		},
		nextScenario: async () => {
			backend.disposed.push("next scenario");
		},
	},
}));
vi.mock("../../e2e/workflows/scenarios-dev.mjs", () => ({ devScenarios: {} }));
vi.mock("../../e2e/workflows/release.mjs", () => ({ releaseScenarios: {} }));

// Catches: the workflow runner logs PASS or exits zero after cleanup fails,
// or a synchronous disposer stops the rest of the matrix.
it("fails the workflow runner after disposal errors but continues the matrix", async () => {
	const argv = process.argv;
	process.argv = [process.execPath, "e2e/workflows/run.mjs"];
	vi.stubEnv("WORKFLOW_E2E_REPS", "1");
	backend.disposed = [];
	const output = vi.spyOn(console, "log").mockImplementation(() => {});
	const exit = vi.spyOn(process, "exit").mockImplementation((code) => {
		throw new Error(`exit ${code}`);
	});
	try {
		// @ts-expect-error Node-only E2E runner has no TypeScript declarations.
		await expect(import("../../e2e/workflows/run.mjs")).rejects.toThrow("exit 1");
		expect(backend.disposed).toEqual(["sync", "async", "oldest", "next scenario"]);
		expect(output.mock.calls.flat().join("\n")).toContain("FAIL failingCleanup cleanup:");
		expect(output.mock.calls.flat().join("\n")).not.toContain("PASS failingCleanup");
		expect(output.mock.calls.flat().join("\n")).toContain("PASS nextScenario");
	} finally {
		process.argv = argv;
		exit.mockRestore();
		output.mockRestore();
		vi.unstubAllEnvs();
	}
});
