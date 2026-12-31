import { type Component, createEffect, createResource, createSignal, For, onCleanup, Show } from "solid-js";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { editorTabsStore } from "../../stores/editorTabs";
import { cx } from "../../utils";
import { writeClipboard } from "../../utils/clipboard";
import { openFileAction } from "../../utils/filePreview";
import p from "../shared/panel.module.css";
import { Button } from "../ui/Button";
import s from "./OutlinePanel.module.css";

export interface OutlineSymbol {
	name: string;
	kind: string;
	filePath: string;
	lineStart: number;
	lineEnd: number | null;
	signature: string | null;
	scopeContext: string | null;
}

export interface OutlinePanelProps {
	visible: boolean;
	onClose: () => void;
}

const KIND_ABBREV: Record<string, string> = {
	Function: "fn",
	Method: "fn",
	Struct: "S",
	Class: "C",
	Interface: "I",
	Enum: "E",
	Const: "c",
	Variable: "v",
	Field: "f",
	Property: "p",
	Type: "T",
	TypeAlias: "T",
	Module: "M",
	Trait: "tr",
	Impl: "im",
};

function kindClass(kind: string): string {
	const normalized = kind.replace(/\s+/g, "");
	const key = `kind${normalized}` as keyof typeof s;
	return s[key] ?? s.kindDefault;
}

// mdkb sends scopeContext as a Rust Debug rendering — "Module",
// "ClassMember { class_name: None }" — never a "::"-joined path. It carries no
// depth, only whether the symbol sits inside a type, so that is all we indent.
export function nestLevel(sym: OutlineSymbol): number {
	return sym.scopeContext?.startsWith("ClassMember") ? 1 : 0;
}

const INIT_COMMAND = "mdkb init";
const INDEX_CHECK_MS = 3000;
/** A new index without symbols for this file after one minute of reads is a normal empty outline. */
const INDEX_READS = 20;

async function readOutline(file: { repoPath: string; filePath: string }): Promise<OutlineSymbol[]> {
	try {
		return await invoke<OutlineSymbol[]>("mdkb_outline", { repoPath: file.repoPath, filePath: file.filePath });
	} catch (e) {
		appLogger.debug("outline", "mdkb_outline failed", { error: String(e) });
		return [];
	}
}

/** mdkb is installed, but the project has no index yet. TUIC never creates one by itself. */
async function needsIndex(repoPath: string): Promise<boolean> {
	if (!repoPath) return false;
	try {
		const status = await invoke<{ available: boolean; hasStore: boolean | null }>("mdkb_status", { repoPath });
		return status.available && status.hasStore === false;
	} catch (e) {
		appLogger.debug("outline", "mdkb_status failed", { error: String(e) });
		return false;
	}
}

const IndexHint: Component = () => {
	const [copied, setCopied] = createSignal(false);
	let timer: ReturnType<typeof setTimeout> | undefined;
	onCleanup(() => clearTimeout(timer));
	const copy = async () => {
		try {
			await writeClipboard(INIT_COMMAND);
			setCopied(true);
			clearTimeout(timer);
			timer = setTimeout(() => setCopied(false), 1500);
		} catch (e) {
			appLogger.error("outline", "Copy failed", e);
		}
	};
	return (
		<div class={s.empty}>
			<div class={s.indexHint}>
				<span>The outline needs an mdkb index: run this in the project folder.</span>
				<span class={s.command}>
					<code>{INIT_COMMAND}</code>
					<Button size="compact" onClick={() => void copy()}>
						{copied() ? "Copied" : "Copy"}
					</Button>
				</span>
			</div>
		</div>
	);
};

export const OutlinePanel: Component<OutlinePanelProps> = (props) => {
	const activeFile = () => {
		const tab = editorTabsStore.getActive();
		if (!tab) return null;
		return { repoPath: tab.repoPath, fsRoot: tab.fsRoot, filePath: tab.filePath };
	};

	const resourceSource = () => (props.visible ? activeFile() : null);

	const [outline, { mutate }] = createResource(resourceSource, async (file) => {
		const symbols = await readOutline(file);
		return { symbols, indexMissing: symbols.length === 0 && (await needsIndex(file.repoPath)) };
	});
	const symbols = () => outline()?.symbols;

	// The repo watcher ignores `.mdkb`, so `mdkb init` raises no revision: ask while the hint is
	// visible. The store exists before its symbols do; the hint stays until they arrive.
	createEffect(() => {
		const file = resourceSource();
		if (!file || !outline()?.indexMissing) return;
		let timer: ReturnType<typeof setTimeout>;
		let stopped = false;
		let reads = 0;
		const check = async () => {
			if (!(await needsIndex(file.repoPath))) {
				const found = await readOutline(file);
				reads += 1;
				if (stopped) return;
				if (found.length > 0 || reads >= INDEX_READS) {
					mutate({ symbols: found, indexMissing: false });
					return;
				}
			}
			if (!stopped) timer = setTimeout(check, INDEX_CHECK_MS);
		};
		timer = setTimeout(check, INDEX_CHECK_MS);
		onCleanup(() => {
			stopped = true;
			clearTimeout(timer);
		});
	});

	const handleClick = (sym: OutlineSymbol) => {
		const file = activeFile();
		if (!file) return;
		openFileAction(sym.filePath, file.repoPath, file.fsRoot, sym.lineStart);
	};

	return (
		<div id="outline-panel" class={s.panel} data-visible={props.visible}>
			<div class={p.header}>
				<div class={p.headerLeft}>
					<span class={p.title}>Outline</span>
					<Show when={symbols()?.length}>
						<span class={p.fileCountBadge}>{symbols()!.length}</span>
					</Show>
				</div>
				<div class={p.headerRight}>
					<Button variant="ghost" class={p.close} onClick={props.onClose} title="Close">
						×
					</Button>
				</div>
			</div>
			<Show when={!outline.loading} fallback={<div class={s.empty}>Loading symbols...</div>}>
				<Show
					when={symbols()?.length}
					fallback={
						<Show
							when={activeFile() && outline()?.indexMissing}
							fallback={
								<div class={s.empty}>{activeFile() ? "No symbols found" : "Open a file to see its outline"}</div>
							}
						>
							<IndexHint />
						</Show>
					}
				>
					<div class={s.symbolList}>
						<For each={symbols()}>
							{(sym) => {
								const level = nestLevel(sym);
								const nestClass = level === 1 ? s.nested1 : level >= 2 ? s.nested2 : undefined;
								return (
									<div
										class={cx(s.symbolItem, nestClass)}
										onClick={() => handleClick(sym)}
										title={sym.signature ?? sym.name}
									>
										<span class={cx(s.kindBadge, kindClass(sym.kind))}>
											{KIND_ABBREV[sym.kind] ?? sym.kind.slice(0, 2).toLowerCase()}
										</span>
										<span class={s.symbolName}>{sym.name}</span>
										<span class={s.lineNum}>{sym.lineStart}</span>
									</div>
								);
							}}
						</For>
					</div>
				</Show>
			</Show>
		</div>
	);
};

export default OutlinePanel;
