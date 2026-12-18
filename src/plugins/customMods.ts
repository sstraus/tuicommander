import { createSignal } from "solid-js";
import { invoke, listen } from "../invoke";
import { appLogger } from "../stores/appLogger";
import { pluginStore } from "../stores/pluginStore";
import { toastsStore } from "../stores/toasts";
import { importPluginModule } from "./pluginModuleImport";
import { pluginRegistry } from "./pluginRegistry";
import type { PluginHost } from "./types";

interface ModFile {
	id: string;
	name: string;
	kind: "js" | "css";
	enabled: boolean;
	sha256: string | null;
	pendingApproval: boolean;
	error: string | null;
}
interface Inventory {
	path: string;
	mods: ModFile[];
}
interface Runtime {
	sha256: string;
	loaded: boolean;
	error: string | null;
	style?: HTMLStyleElement;
}
type Activate = (host: PluginHost, signal?: AbortSignal) => void | (() => void) | Promise<undefined | (() => void)>;

const [inventory, setInventory] = createSignal<Inventory>({ path: "", mods: [] });
const [runtime, setRuntime] = createSignal(new Map<string, Runtime>());
const [rejected, setRejected] = createSignal(new Map<string, string>());
const [reviewTarget, setReviewTarget] = createSignal<ModFile>();
const [reviewText, setReviewText] = createSignal("");
const notified = new Map<string, string>();
let queue = Promise.resolve();

function put(id: string, value?: Runtime) {
	setRuntime((previous) => {
		const next = new Map(previous);
		if (value) next.set(id, value);
		else next.delete(id);
		return next;
	});
}

async function unload(id: string) {
	runtime().get(id)?.style?.remove();
	await pluginRegistry.unregister(id);
	put(id);
}

function failure(file: ModFile, message: string) {
	pluginStore.getLogger(file.id).error(message);
	appLogger.error("plugin", `[${file.id}] ${message}`);
	toastsStore.add(`Custom mod: ${file.name}`, message, "error");
}

async function load(file: ModFile, sha256: string) {
	try {
		const source = await invoke<string | null>("read_custom_mod", { id: file.id, sha256 });
		if (source == null) return;
		await unload(file.id);
		if (file.kind === "css") {
			const style = document.createElement("style");
			style.dataset.customMod = file.name;
			style.textContent = source;
			document.head.append(style);
			put(file.id, { sha256, loaded: true, error: null, style });
			return;
		}
		const url = URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
		try {
			const module = (await importPluginModule(url)) as { default?: Activate };
			if (typeof module.default !== "function") throw new Error("Expected a default-export function");
			const activate = module.default;
			let cleanup: (() => void) | undefined;
			const loaded = await pluginRegistry.register({
				id: file.id,
				async onload(host, signal) {
					const dispose = await activate(host, signal);
					if (typeof dispose !== "function") return;
					if (signal?.aborted) dispose();
					else cleanup = dispose;
				},
				onunload: () => cleanup?.(),
			});
			const error = loaded ? null : (pluginStore.getLogger(file.id).getEntries().at(-1)?.message ?? "Load failed");
			put(file.id, { sha256, loaded, error });
			if (error) failure(file, error);
		} finally {
			URL.revokeObjectURL(url);
		}
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		put(file.id, { sha256, loaded: false, error: message });
		failure(file, message);
	}
}

function reject(file: ModFile) {
	if (!file.sha256) return;
	const hash = file.sha256;
	setRejected((previous) => new Map(previous).set(file.id, hash));
	toastsStore.removeGroup(file.id);
	setReviewTarget();
}

async function review(file: ModFile) {
	try {
		const result = await invoke<{ text: string }>("review_custom_mod", { id: file.id, sha256: file.sha256 });
		setReviewText(result.text);
		setReviewTarget(file);
	} catch (error) {
		failure(file, String(error));
	}
}

async function approve(file: ModFile) {
	setReviewTarget();
	try {
		if (await invoke<boolean>("request_custom_mod_approval", { id: file.id, sha256: file.sha256 })) {
			toastsStore.removeGroup(file.id);
			await refresh();
		}
	} catch (error) {
		failure(file, String(error));
	}
}

function notify(file: ModFile) {
	if (!file.sha256 || notified.get(file.id) === file.sha256 || rejected().get(file.id) === file.sha256) return;
	toastsStore.removeGroup(file.id);
	notified.set(file.id, file.sha256);
	toastsStore.add(
		`Custom mod: ${file.name}`,
		"Review and approve this version before it runs.",
		"warn",
		false,
		{ label: "Review", onClick: () => void review(file) },
		0,
		undefined,
		undefined,
		true,
		{ dismissGroup: file.id },
	);
}

function refresh(reload?: string | null): Promise<void> {
	queue = queue
		.then(async () => {
			const current = await invoke<Inventory>("list_custom_mods");
			setInventory(current);
			const ids = new Set(current.mods.map((file) => file.id));
			for (const id of runtime().keys()) if (!ids.has(id)) await unload(id);
			for (const id of notified.keys()) {
				if (ids.has(id)) continue;
				notified.delete(id);
				toastsStore.removeGroup(id);
			}
			for (const file of current.mods) {
				const previous = runtime().get(file.id);
				if (rejected().has(file.id) && rejected().get(file.id) !== file.sha256) {
					setRejected((entries) => {
						const next = new Map(entries);
						next.delete(file.id);
						return next;
					});
				}
				if (!file.enabled && previous) await unload(file.id);
				if (file.pendingApproval) notify(file);
				else if (notified.delete(file.id)) toastsStore.removeGroup(file.id);
				if (!file.enabled || file.pendingApproval || !file.sha256) continue;
				if (previous?.sha256 !== file.sha256 || reload === "*" || reload === file.id) await load(file, file.sha256);
			}
			await invoke("report_custom_mod_status", {
				statuses: Array.from(runtime(), ([id, { loaded, error }]) => ({ id, loaded, error })),
			});
		})
		.catch((error) => appLogger.error("plugin", "Cannot refresh custom mods", String(error)));
	return queue;
}

export async function startCustomMods(): Promise<() => void> {
	const stop = await listen<{ reload: string | null }>(
		"custom-mods-changed",
		({ payload }) => void refresh(payload.reload),
	);
	void refresh();
	return stop;
}

export const customMods = {
	inventory,
	runtime,
	rejected,
	reviewTarget,
	reviewText,
	review,
	approve,
	reject,
	closeReview: () => setReviewTarget(),
	async setEnabled(file: ModFile, enabled: boolean) {
		try {
			await invoke("set_custom_mod_enabled", { id: file.id, enabled });
			await refresh();
		} catch (error) {
			failure(file, String(error));
		}
	},
};
