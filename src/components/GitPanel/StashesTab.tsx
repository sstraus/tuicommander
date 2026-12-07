import { type Component, createEffect, createSignal, For, on, onCleanup, Show } from "solid-js";
import { useSmartPrompts } from "../../hooks/useSmartPrompts";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { promptLibraryStore } from "../../stores/promptLibrary";
import { repositoriesStore } from "../../stores/repositories";
import { toastsStore } from "../../stores/toasts";
import { cx } from "../../utils";
import { ConfirmDialog } from "../ConfirmDialog/ConfirmDialog";
import { Button } from "../ui/Button";
import s from "./StashesTab.module.css";
import { checkStash } from "./stashCheck";

/** Mirrors the Rust StashEntry struct from git.rs */
interface StashEntry {
	index: number;
	ref_name: string;
	message: string;
	hash: string;
}

export interface StashesTabProps {
	onRetainChange?: (retain: boolean) => void;
	repoPath: string | null;
}

/** Classify a diff line for syntax coloring */
function diffLineClass(line: string): string {
	if (line.startsWith("@@")) return s.diffHunk;
	if (line.startsWith("+")) return s.diffAdd;
	if (line.startsWith("-")) return s.diffDel;
	return s.diffContext;
}

export const StashesTab: Component<StashesTabProps> = (props) => {
	const [stashes, setStashes] = createSignal<StashEntry[]>([]);
	const [loading, setLoading] = createSignal(false);
	const [busyRef, setBusyRef] = createSignal<string | null>(null);
	const [expandedRef, setExpandedRef] = createSignal<string | null>(null);
	const [diffs, setDiffs] = createSignal<Record<string, string>>({});
	const [diffLoading, setDiffLoading] = createSignal<Record<string, boolean>>({});
	const [focusedIndex, setFocusedIndex] = createSignal(-1);
	const { executeSmartPrompt, canExecute } = useSmartPrompts();
	const [checking, setChecking] = createSignal(false);
	const [checkNotes, setCheckNotes] = createSignal<Record<string, string>>({});

	// Confirm dialog state
	const [confirmVisible, setConfirmVisible] = createSignal(false);
	const [confirmTitle, setConfirmTitle] = createSignal("");
	const [confirmMessage, setConfirmMessage] = createSignal("");
	const [confirmAction, setConfirmAction] = createSignal<(() => void) | null>(null);
	createEffect(() => props.onRetainChange?.(Boolean(confirmVisible() || busyRef())));
	onCleanup(() => props.onRetainChange?.(false));

	const [loadError, setLoadError] = createSignal<string | null>(null);
	let fetchSeq = 0;
	let fetchedRepo: string | null = null;

	/** Drop the per-ref diff, check note and expansion of every ref whose stash changed.
	 *  `stash@{n}` is positional: a pop, drop or push moves a different stash onto it. */
	function pruneStaleRefs(next: StashEntry[], sameRepo: boolean) {
		const nextHash = new Map(next.map((e) => [e.ref_name, e.hash]));
		const prevHash = new Map(stashes().map((e) => [e.ref_name, e.hash]));
		const stale = (ref: string) => !sameRepo || nextHash.get(ref) !== prevHash.get(ref);
		const keep = <T,>(rec: Record<string, T>) =>
			Object.fromEntries(Object.entries(rec).filter(([ref]) => ref === "" || !stale(ref)));
		setDiffs(keep);
		setDiffLoading(keep);
		setCheckNotes(keep);
		const expanded = expandedRef();
		if (expanded && stale(expanded)) setExpandedRef(null);
	}

	async function fetchStashes(repoPath: string) {
		const seq = ++fetchSeq;
		const sameRepo = fetchedRepo === repoPath;
		if (!sameRepo || stashes().length === 0) setLoading(true);
		let result: StashEntry[] = [];
		let failure: string | null = null;
		try {
			result = await invoke<StashEntry[]>("get_stash_list", { path: repoPath });
		} catch (err) {
			if (seq !== fetchSeq) return;
			appLogger.warn("git", "Failed to load stash list", err);
			failure = String(err);
		}
		// A newer fetch (repo switch or git-state bump) owns the state now.
		if (seq !== fetchSeq) return;
		pruneStaleRefs(result, sameRepo);
		fetchedRepo = repoPath;
		setStashes(result);
		setLoadError(failure);
		setLoading(false);
	}

	// Re-fetch when the repo changes or its git state moves. The GIT revision,
	// not the general one: a stash is a ref, and `git stash` writes
	// `.git/refs/stash` — which the watcher reports as git-state.
	createEffect(
		on(
			() => {
				const repoPath = props.repoPath;
				const rev = repoPath ? repositoriesStore.getGitRevision(repoPath) : 0;
				return `${repoPath ?? ""}:${rev}`;
			},
			() => {
				const repoPath = props.repoPath;
				if (repoPath) void fetchStashes(repoPath);
			},
		),
	);

	async function runStashCommand(command: string, stashRef: string) {
		const repoPath = props.repoPath;
		if (!repoPath) return;
		setBusyRef(stashRef);
		try {
			await invoke<void>(command, { path: repoPath, stashRef });
			await fetchStashes(repoPath);
		} catch (err) {
			appLogger.error("git", `${command} failed`, err);
			toastsStore.add("Stash action failed", `${command}: ${String(err)}`, "error", true);
		} finally {
			setBusyRef(null);
		}
	}

	/** Check one stash, or every listed stash when `refs` has several. Stashes are
	 *  checked oldest first (highest index): a drop shifts only higher indexes, already done. */
	async function handleCheck(refs: string[]) {
		const repoPath = props.repoPath;
		const prompt = promptLibraryStore.getSmartById("smart-stash-check");
		if (!repoPath || !prompt) return;
		const gate = canExecute(prompt);
		if (!gate.ok) {
			setCheckNotes({ "": gate.reason ?? "Cannot run the stash check" });
			return;
		}
		setChecking(true);
		setCheckNotes({});
		try {
			for (const ref of refs) {
				try {
					const r = await checkStash(repoPath, ref, prompt, executeSmartPrompt);
					setCheckNotes((prev) => ({ ...prev, [ref]: r.summary }));
					if (r.dropped) await fetchStashes(repoPath);
				} catch (err) {
					appLogger.error("git", `Stash check failed for ${ref}`, err);
					setCheckNotes((prev) => ({ ...prev, [ref]: `kept: ${String(err)}` }));
				}
			}
		} finally {
			setChecking(false);
		}
	}

	function handleApply(refName: string) {
		void runStashCommand("git_stash_apply", refName);
	}

	function showConfirm(title: string, message: string, action: () => void) {
		setConfirmTitle(title);
		setConfirmMessage(message);
		setConfirmAction(() => action);
		setConfirmVisible(true);
	}

	function handlePop(refName: string) {
		showConfirm(
			"Pop Stash",
			`Apply and remove "${refName}"?\nThis cannot be undone.`,
			() => void runStashCommand("git_stash_pop", refName),
		);
	}

	function handleDrop(refName: string) {
		showConfirm(
			"Drop Stash",
			`Permanently delete "${refName}"?\nThis cannot be undone.`,
			() => void runStashCommand("git_stash_drop", refName),
		);
	}

	function handleConfirm() {
		const action = confirmAction();
		setConfirmVisible(false);
		setConfirmAction(null);
		if (action) action();
	}

	function handleConfirmClose() {
		setConfirmVisible(false);
		setConfirmAction(null);
	}

	async function toggleDiff(refName: string) {
		if (expandedRef() === refName) {
			setExpandedRef(null);
			return;
		}
		setExpandedRef(refName);

		if (!props.repoPath) return;
		// Fetch diff if not cached
		if (!diffs()[refName]) {
			setDiffLoading((prev) => ({ ...prev, [refName]: true }));
			try {
				const diff = await invoke<string>("git_stash_show", {
					path: props.repoPath,
					stashRef: refName,
				});
				setDiffs((prev) => ({ ...prev, [refName]: diff }));
			} catch (err) {
				appLogger.warn("git", "Failed to load stash diff", err);
				setDiffs((prev) => ({ ...prev, [refName]: "" }));
			} finally {
				setDiffLoading((prev) => ({ ...prev, [refName]: false }));
			}
		}
	}

	function handleListKeyDown(e: KeyboardEvent) {
		const tag = (e.target as HTMLElement)?.tagName;
		if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;

		const total = stashes().length;
		if (total === 0) return;

		const idx = focusedIndex();

		if (e.key === "ArrowDown") {
			e.preventDefault();
			setFocusedIndex(Math.min(idx + 1, total - 1));
			return;
		}
		if (e.key === "ArrowUp") {
			e.preventDefault();
			setFocusedIndex(Math.max(idx - 1, 0));
			return;
		}
		if (e.key === "Enter" && idx >= 0 && idx < total) {
			e.preventDefault();
			toggleDiff(stashes()[idx].ref_name);
			return;
		}
	}

	return (
		<div class={s.container} onKeyDown={handleListKeyDown} tabIndex={-1}>
			<Show when={!loading()} fallback={<div class={s.empty}>Loading stashes...</div>}>
				<Show
					when={stashes().length > 0}
					fallback={
						<div class={s.empty} role={loadError() ? "alert" : undefined}>
							{loadError() ? `Failed to load stashes: ${loadError()}` : "No stashes"}
						</div>
					}
				>
					<div class={s.scrollContainer}>
						<div class={s.stashActions}>
							<Button
								size="compact"
								disabled={checking()}
								onClick={() =>
									void handleCheck(
										stashes()
											.map((x) => x.ref_name)
											.reverse(),
									)
								}
							>
								Check all
							</Button>
							<Show when={checkNotes()[""]}>
								<span>{checkNotes()[""]}</span>
							</Show>
						</div>
						<For each={stashes()}>
							{(stash, i) => {
								const isBusy = () => busyRef() === stash.ref_name;
								const isExpanded = () => expandedRef() === stash.ref_name;
								const diff = () => diffs()[stash.ref_name];
								const isDiffLoading = () => diffLoading()[stash.ref_name];
								const isFocused = () => focusedIndex() === i();

								return (
									<div
										class={cx(s.stashEntry, isFocused() && s.stashEntryFocused)}
										onClick={() => setFocusedIndex(i())}
									>
										{/* Line 1: ref name + message */}
										<div class={s.stashHeader} title={`${stash.ref_name}  ${stash.message}`}>
											<span class={s.stashRef}>{stash.ref_name}</span>
											<span class={s.stashMessage}>{stash.message}</span>
										</div>
										{/* Line 2: action buttons + diff toggle */}
										<div class={s.stashActions}>
											<Button size="compact" onClick={() => handleApply(stash.ref_name)} disabled={isBusy()}>
												Apply
											</Button>
											<Button size="compact" onClick={() => handlePop(stash.ref_name)} disabled={isBusy()}>
												Pop
											</Button>
											<Button
												size="compact"
												onClick={() => void handleCheck([stash.ref_name])}
												disabled={isBusy() || checking()}
											>
												Check
											</Button>
											<Button
												size="compact"
												variant="danger"
												onClick={() => handleDrop(stash.ref_name)}
												disabled={isBusy()}
											>
												Drop
											</Button>
											<Button
												size="compact"
												variant="ghost"
												aria-expanded={isExpanded()}
												onClick={() => toggleDiff(stash.ref_name)}
											>
												<span class={cx(s.chevron, isExpanded() && s.chevronOpen)}>&#9654;</span>
												Show diff
											</Button>
										</div>
										<Show when={checkNotes()[stash.ref_name]}>
											<div class={s.diffLoading}>{checkNotes()[stash.ref_name]}</div>
										</Show>
										{/* Expandable diff preview */}
										<Show when={isExpanded()}>
											<div class={s.diffPreview}>
												<Show when={!isDiffLoading()} fallback={<div class={s.diffLoading}>Loading diff...</div>}>
													<Show when={diff()} fallback={<div class={s.diffLoading}>No diff available</div>}>
														<For each={diff()!.split("\n")}>
															{(line) => <div class={cx(s.diffLine, diffLineClass(line))}>{line}</div>}
														</For>
													</Show>
												</Show>
											</div>
										</Show>
									</div>
								);
							}}
						</For>
					</div>
				</Show>
			</Show>

			<ConfirmDialog
				visible={confirmVisible()}
				title={confirmTitle()}
				message={confirmMessage()}
				confirmLabel="Confirm"
				kind="warning"
				onClose={handleConfirmClose}
				onConfirm={handleConfirm}
			/>
		</div>
	);
};

export default StashesTab;
