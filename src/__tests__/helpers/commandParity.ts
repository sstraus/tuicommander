import { readFileSync } from "node:fs";

function rustSource(file: string): string {
	return readFileSync(`src-tauri/src/${file}.rs`, "utf8").replace(/^\s*\/\/[^\n]*$/gm, "");
}

export function tauriCommandNames(): string[] {
	const lib = rustSource("lib");
	const handler = lib.match(/\.invoke_handler\(tauri::generate_handler!\[([\s\S]*?)^\s*\]\)/m)?.[1];
	if (!handler) throw new Error("Desktop Tauri generate_handler! registration not found");

	// The renamed IPC commands are the boot wrappers in lib.rs. Resolve their
	// public names from their attributes, not from a copy of the alias list.
	const aliases = new Map(
		Array.from(
			lib.matchAll(/#\[tauri::command\(rename = "(\w+)"\)\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)/g),
			([, name, symbol]) => [symbol, name],
		),
	);
	return handler
		.replace(/^\s*#\[cfg\([^\n]*\)\]/gm, "")
		.split(",")
		.map((part) => part.trim())
		.filter(Boolean)
		.map((command) => {
			const symbol = command.match(/^(?:\w+::)*(\w+)$/)?.[1];
			if (!symbol) throw new Error(`Unsupported Tauri handler entry: ${command}`);
			return aliases.get(symbol) ?? symbol;
		});
}

export const ROUTE_ARG = "__tuic_parity_arg__";

function routerFunction(source: string, name: string): string {
	const start = source.search(new RegExp(`^.*\\bfn ${name}\\(`, "m"));
	const end = source.indexOf("\n}", start);
	if (start < 0 || end < 0) throw new Error(`Router function not found: ${name}`);
	return source.slice(start, end);
}

// Read a .route() argument list without treating a handler's or layer's
// arguments as route methods. Strings can contain parentheses too.
function methodRouterCalls(route: string): string[] {
	const methods = [];
	const tokens = route.matchAll(/"(?:\\.|[^"\\])*"|\b(\w+)\s*(?=\()|[()]/g);
	let depth = 1;
	for (const [token, call] of tokens) {
		if (call && depth === 1) methods.push(call);
		if (token === "(") depth++;
		if (token === ")" && --depth === 0) return methods;
	}
	throw new Error("Unclosed Axum route registration");
}

export function desktopHttpBindings(): Set<string> {
	const mod = rustSource("mcp_http/mod");
	const bindings = new Set<string>();
	function collect(source: string, name: string, prefix = "") {
		const router = routerFunction(source, name);
		for (const { index, 0: call, 1: path } of router.matchAll(/\.route\(\s*(?:"([^"]+)"\s*,\s*)?/g)) {
			if (!path) throw new Error(`Expected a literal path in ${name}: ${router.slice(index, index + 80)}`);
			const [method, ...chained] = methodRouterCalls(router.slice(index + call.length));
			const methods = [method, ...chained.filter((method) => method !== "layer" && method !== "route_layer")];
			for (const verb of methods) {
				if (!verb || !/^(get|post|put|delete|patch|head|options|trace|connect)$/.test(verb)) {
					throw new Error(`Unsupported Axum method registration in ${name}: ${path} (${verb})`);
				}
				bindings.add(`${verb.toUpperCase()} ${prefix}${path.replace(/\{[^}]+\}/g, ROUTE_ARG)}`);
			}
		}
		for (const { index, 1: mount, 2: module, 3: child } of router.matchAll(
			/\.nest\(\s*(?:"([^"]+)"\s*,\s*(?:(\w+)::)?(\w+)\(\s*\))?/g,
		)) {
			if (!mount || !child) throw new Error(`Unsupported Axum nest in ${name}: ${router.slice(index, index + 80)}`);
			collect(module ? rustSource(`mcp_http/${module}`) : source, child, prefix + mount);
		}
	}

	const desktop = routerFunction(mod, "build_router");
	collect(mod, "build_router");
	if (/\.merge\(\s*shared_routes\(\)\s*\)/.test(desktop)) collect(mod, "shared_routes");
	if (/\bpublic_routes\(/.test(desktop)) collect(mod, "public_routes");
	return bindings;
}
