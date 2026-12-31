// Fails when shared client code depends on a page or on a component, so that a
// client without a DOM can load it.
//
//   Load   Every module in MODULES is bundled and evaluated with the globals of
//          React Native and a test platform. A `.tsx` or `.css` file in its graph
//          fails with the import chain that brought it in, and so does an error
//          while it loads.
//   Types  The transport files of scripts/client-core/tsconfig.json are checked
//          without the DOM library.
//
// Known limit: a store that reads `window` inside a function passes, because
// only loading is checked there. Add a store to the type check when it is split.
//
// `--self-test` proves that each kind of violation is refused.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { build } from "vite";
import { testTmpRoot } from "./test-tmp-root.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const TYPE_CONFIG = path.join(ROOT, "scripts/client-core/tsconfig.json");
const MODULES = [
	"src/transport.ts",
	"src/transportRuntime.ts",
	"src/utils/sendCommand.ts",
	"src/utils/openFileLink.ts",
	"src/mobile/useSessions.ts",
	"src/mobile/utils/deriveStatus.ts",
	"src/hooks/useWaitingItems.ts",
	"src/stores/agentsSection.ts",
	"src/stores/aiChatTabs.ts",
	"src/stores/dictation.ts",
	"src/stores/inbox.ts",
	"src/stores/mcpPopup.ts",
	"src/components/AIChatPanel/useAcpChat.ts",
];
// The page implementation, and desktop helpers of which shared code calls only `isWindows`.
const PAGE_FILES = ["src/transport/browserPlatform.ts", "src/platform.ts"];

const ENTRY = "\0client-core-entry";
const relative = (file) => path.relative(ROOT, file);

/** Bundle one module behind a test platform. Returns the code and the visual files it reached. */
async function bundle(file) {
	const visual = [];
	const plugin = {
		name: "client-core",
		enforce: "pre",
		resolveId: (id) => (id === ENTRY ? id : undefined),
		load(id) {
			if (id === ENTRY) {
				return `import "${ENTRY}-platform"; import * as loaded from ${JSON.stringify(file)}; globalThis.loaded = Object.keys(loaded);`;
			}
			if (!/\.(tsx|css)$/.test(id.split("?")[0])) return undefined;
			visual.push(id);
			return { code: "export default {};", moduleSideEffects: false };
		},
		buildEnd() {
			for (const [index, id] of visual.entries()) visual[index] = chainTo(this, id);
		},
	};
	const platform = {
		name: "client-core-platform",
		enforce: "pre",
		resolveId: (id) => (id === `${ENTRY}-platform` ? id : undefined),
		load: (id) =>
			id === `${ENTRY}-platform`
				? `import { setClientPlatform } from ${JSON.stringify(path.join(ROOT, "src/transport/clientPlatform.ts"))};
				   setClientPlatform({
				     baseUrl: () => "http://computer.test",
				     openEvents: () => ({ readyState: 0, onopen: null, onerror: null, addEventListener() {}, close() {} }),
				     storage: { getItem: () => null, setItem() {} },
				     onStorageChange() {},
				   });`
				: undefined,
	};
	const result = await build({
		root: ROOT,
		configFile: false,
		envFile: false,
		publicDir: false,
		logLevel: "silent",
		resolve: { conditions: ["import"], mainFields: ["module", "main"] },
		plugins: [plugin, platform],
		build: {
			write: false,
			minify: false,
			target: "es2022",
			rollupOptions: { input: ENTRY, treeshake: false, shimMissingExports: true, output: { format: "iife", codeSplitting: false } },
		},
	});
	const output = Array.isArray(result) ? result[0].output : result.output;
	return { code: output.find((part) => part.type === "chunk").code, visual };
}

/** Shortest import chain from the entry to `target`. */
function chainTo(context, target) {
	const chain = [target];
	const seen = new Set(chain);
	const queue = [[target]];
	while (queue.length) {
		const route = queue.shift();
		for (const importer of context.getModuleInfo(route[0])?.importers ?? []) {
			if (importer === ENTRY) return route.map(relative).join(" > ");
			if (seen.has(importer)) continue;
			seen.add(importer);
			queue.push([importer, ...route]);
		}
	}
	return relative(target);
}

/** What React Native defines. It has `window` and `navigator`, but no page behind them. */
function reactNativeGlobals() {
	const context = {
		console: { log() {}, info() {}, warn() {}, error() {}, debug() {} },
		setTimeout: () => 0,
		clearTimeout() {},
		setInterval: () => 0,
		clearInterval() {},
		queueMicrotask,
		performance,
		URL,
		URLSearchParams,
		TextEncoder,
		TextDecoder,
		AbortController,
		WebSocket: class {},
		fetch: () => new Promise(() => {}),
		navigator: { product: "ReactNative" },
	};
	context.window = context;
	context.self = context;
	return context;
}

async function checkLoad(file) {
	let built;
	try {
		built = await bundle(file);
	} catch (error) {
		return [`${relative(file)}: does not bundle: ${error.message}`];
	}
	if (built.visual.length) return built.visual.map((chain) => `${relative(file)}: imports a visual file: ${chain}`);
	const context = reactNativeGlobals();
	try {
		vm.runInNewContext(built.code, context, { timeout: 5000 });
		if (!Array.isArray(context.loaded)) throw new Error("the module did not finish loading");
		return [];
	} catch (error) {
		return [`${relative(file)}: fails while it loads: ${error.message}`];
	}
}

function checkTypes(config) {
	const tsc = path.join(ROOT, "node_modules/.bin/tsc");
	const run = spawnSync(tsc, ["-p", config, "--pretty", "false"], {
		cwd: ROOT,
		encoding: "utf8",
		shell: process.platform === "win32",
	});
	if (run.error) return [`type check did not start: ${run.error.message}`];
	const lines = `${run.stdout}${run.stderr}`.split(/\r?\n/).filter((line) => /error TS\d+/.test(line));
	if (run.status !== 0 && !lines.length) return [`type check failed: ${run.stdout}${run.stderr}`];
	return lines.filter((line) => !PAGE_FILES.some((file) => line.startsWith(`${file}(`)));
}

async function selfTest() {
	const scratchRoot = testTmpRoot();
	fs.mkdirSync(scratchRoot, { recursive: true });
	const dir = fs.realpathSync(fs.mkdtempSync(path.join(scratchRoot, "tuic-client-core-")));
	const write = (name, text) => {
		const file = path.join(dir, name);
		fs.writeFileSync(file, text);
		return file;
	};
	const expect = (label, problems, pattern) => {
		const ok = pattern ? problems.length === 1 && pattern.test(problems[0]) : problems.length === 0;
		if (!ok) throw new Error(`${label}: unexpected result ${JSON.stringify(problems)}`);
	};
	try {
		write("view.tsx", "export const View = () => <div />;\n");
		write("style.css", "a { color: red; }\n");
		write("middle.ts", 'export { View } from "./view";\n');
		expect("clean store", await checkLoad(write("clean.ts", "export const late = () => window.location.origin;\n")));
		expect(
			"component import",
			await checkLoad(write("component.ts", 'import { View } from "./middle";\nexport const v = View;\n')),
			/component\.ts > .*middle\.ts > .*view\.tsx$/,
		);
		expect("style import", await checkLoad(write("styled.ts", 'import "./style.css";\n')), /style\.css$/);
		expect(
			"page address at load",
			await checkLoad(write("address.ts", "export const origin = window.location.origin;\n")),
			/fails while it loads: .*origin/,
		);
		const typeConfig = (source) => {
			const file = write("typed.ts", source);
			return write(
				"tsconfig.json",
				JSON.stringify({ extends: TYPE_CONFIG, files: [path.join(path.dirname(TYPE_CONFIG), "globals.d.ts"), file] }),
			);
		};
		expect("typed store", checkTypes(typeConfig("export const wait = () => setTimeout(() => {}, 1);\n")));
		expect(
			"page address in a function",
			checkTypes(typeConfig("export const late = () => window.location.origin;\n")),
			/Cannot find name 'window'/,
		);
		process.stdout.write("Client core checker: clean modules pass, page and component dependencies fail\n");
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
}

if (process.argv.includes("--self-test")) {
	await selfTest();
} else {
	const loads = await Promise.all(MODULES.map((module) => checkLoad(path.join(ROOT, module))));
	const problems = [...loads.flat(), ...checkTypes(TYPE_CONFIG)];
	if (problems.length) {
		process.stderr.write(`Shared client code needs a page or a component:\n${problems.map((p) => `  ${p}\n`).join("")}`);
		process.exit(1);
	}
	process.stdout.write(`Client core: ${MODULES.length} modules load without a page, transport types need no DOM\n`);
}
