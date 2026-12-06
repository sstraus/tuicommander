import assert from "node:assert/strict";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { createServer } from "vite";
import { acpHmr } from "./acp-hmr.mjs";

// A partial update would instantiate a second store while old subscriptions still write.
test("Vite reloads the document for ACP state updates but keeps ordinary hot updates", { timeout: 15000 }, async (t) => {
	const root = await mkdtemp(join(tmpdir(), "acp-hmr-"));
	t.after(() => rm(root, { recursive: true, force: true }));
	const paths = ["src/stores/acpTranscript.ts", "src/stores/acpTranscriptUpdates.ts", "src/ordinary.ts"];
	for (const path of paths) {
		await mkdir(join(root, path, ".."), { recursive: true });
		await writeFile(join(root, path), "export const value = 1; import.meta.hot.accept();\n");
	}
	const server = await createServer({
		root,
		configFile: false,
		logLevel: "silent",
		plugins: [acpHmr()],
		optimizeDeps: { noDiscovery: true },
		server: { host: "127.0.0.1", port: 0, watch: null },
	});
	t.after(() => server.close());
	await server.listen();
	const { port } = server.httpServer.address();
	const origin = `http://127.0.0.1:${port}`;
	const client = await (await fetch(`${origin}/@vite/client`)).text();
	const token = /const wsToken = "([^"]+)"/.exec(client)?.[1];
	assert.ok(token);
	const socket = new WebSocket(`ws://127.0.0.1:${port}/?token=${token}`, "vite-hmr");
	t.after(() => socket.close());
	function nextMessage(type) {
		return new Promise((resolve, reject) => {
			const signal = AbortSignal.timeout(3000);
			signal.addEventListener("abort", () => reject(new Error(`No ${type} from Vite`)), { once: true });
			socket.addEventListener("message", (event) => {
				const payload = JSON.parse(event.data);
				if (payload.type === type) resolve(payload);
			}, { signal });
		});
	}
	const updates = [];
	socket.addEventListener("message", (event) => {
		const { type } = JSON.parse(event.data);
		if (type === "full-reload" || type === "update") updates.push(type);
	});
	await nextMessage("connected");
	for (const [index, type] of ["full-reload", "full-reload", "update"].entries()) {
		const path = paths[index];
		assert.equal((await fetch(`${origin}/${path}`)).status, 200);
		await writeFile(join(root, path), "export const value = 42; import.meta.hot.accept();\n");
		const message = nextMessage(type);
		server.watcher.emit("change", join(root, path));
		await message;
		assert.match(await (await fetch(`${origin}/${path}`)).text(), /value = 42/);
	}
	assert.deepEqual(updates, ["full-reload", "full-reload", "update"]);
});
