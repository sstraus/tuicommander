import { relative, sep } from "node:path";

// These modules own one live ACP projection per document. Fast Refresh can
// replace only one side of it, leaving two subscribers sharing one cursor.
const acpStateOwners = new Set([
	"src/components/AIChatPanel/useAcpChat.ts",
	"src/services/acpClient.ts",
	"src/services/acpStream.ts",
	"src/stores/acp.ts",
	"src/stores/acpTranscript.ts",
	// These reducers can invalidate the transcript store through their imports.
	"src/stores/acpTranscriptUpdates.ts",
	"src/stores/acpTerminalOutput.ts",
	"src/utils/egoMeta.ts",
]);

export function acpHmr() {
	return {
		name: "tuic-acp-hmr",
		apply: "serve",
		hotUpdate({ file, modules, timestamp, server }) {
			if (this.environment.name !== "client" || modules.length === 0) return;
			if (!acpStateOwners.has(relative(server.config.root, file).split(sep).join("/"))) return;
			const invalidated = new Set();
			for (const module of modules) {
				this.environment.moduleGraph.invalidateModule(module, invalidated, timestamp, true);
			}
			this.environment.hot.send({ type: "full-reload" });
			return [];
		},
	};
}
