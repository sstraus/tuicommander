import { type Component, createSignal, For, Show } from "solid-js";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { repositoriesStore } from "../../stores/repositories";
import { Button } from "../ui/Button";
import s from "./WorktreeManager.module.css";

/** Backend-authored listing of one checkout under `__archived/`. */
interface ArchivedCheckout {
	path: string;
	name: string;
	branch: string | null;
	size_bytes: number;
	status: string[];
	changed_entries: number;
	ignored_entries: number;
	non_build_ignored: string[];
	non_build_ignored_entries: number;
	cow_clone_ignored: string[];
	cow_clone_ignored_entries: number;
	identical_to_main_ignored: string[];
	identical_to_main_ignored_entries: number;
	blocked: string | null;
}

interface ArchivedRemovalReport {
	removed: string[];
	failed: Array<{ path: string; error: string }>;
}

interface RepoArchives {
	repoPath: string;
	repoName: string;
	checkouts: ArchivedCheckout[];
}

function formatSize(bytes: number): string {
	if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
	if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
	return `${Math.ceil(bytes / 1024)} KB`;
}

/** Lists every archived checkout of the given repos with size, Git status, the
 *  ignored files that no build regenerates and, apart, the unmodified
 *  copy-on-write clones and the files identical to the main checkout; asks one confirmation and removes them, keeping every branch. */
export const ArchivedWorktrees: Component<{ repos: Array<{ path: string; name: string }> }> = (props) => {
	const [archives, setArchives] = createSignal<RepoArchives[] | null>(null);
	const [loading, setLoading] = createSignal(false);
	const [confirming, setConfirming] = createSignal(false);
	const [report, setReport] = createSignal<ArchivedRemovalReport | null>(null);

	const removable = () => (archives() ?? []).flatMap((repo) => repo.checkouts.filter((checkout) => !checkout.blocked));
	const removableSize = () => removable().reduce((total, checkout) => total + checkout.size_bytes, 0);

	async function load() {
		setLoading(true);
		setConfirming(false);
		try {
			const listed = await Promise.all(
				props.repos.map(async (repo) => ({
					repoPath: repo.path,
					repoName: repo.name,
					checkouts: await invoke<ArchivedCheckout[]>("list_archived_worktrees", { repoPath: repo.path }),
				})),
			);
			setArchives(listed.filter((repo) => repo.checkouts.length > 0));
		} catch (err) {
			appLogger.warn("git", "list_archived_worktrees failed", err);
			setReport({ removed: [], failed: [{ path: "", error: String(err) }] });
		} finally {
			setLoading(false);
		}
	}

	async function removeAll() {
		setConfirming(false);
		const merged: ArchivedRemovalReport = { removed: [], failed: [] };
		for (const repo of archives() ?? []) {
			const paths = repo.checkouts.filter((checkout) => !checkout.blocked).map((checkout) => checkout.path);
			if (paths.length === 0) continue;
			try {
				const result = await invoke<ArchivedRemovalReport>("remove_archived_worktrees", {
					repoPath: repo.repoPath,
					paths,
				});
				merged.removed.push(...result.removed);
				merged.failed.push(...result.failed);
				if (result.removed.length > 0) repositoriesStore.bumpRevision(repo.repoPath);
			} catch (err) {
				merged.failed.push(...paths.map((path) => ({ path, error: String(err) })));
			}
		}
		setReport(merged);
		await load();
	}

	return (
		<div class={s.archived}>
			<div class={s.archivedBar}>
				<Button onClick={load} disabled={loading() || props.repos.length === 0}>
					{archives() ? "Refresh archived worktrees" : "Show archived worktrees"}
				</Button>
				<Show when={removable().length > 0 && !confirming()}>
					<Button variant="danger" onClick={() => setConfirming(true)}>
						Remove archived worktrees ({removable().length})
					</Button>
				</Show>
				<Show when={confirming()}>
					<span>
						Remove {removable().length} archived checkouts ({formatSize(removableSize())})? Branches and their commits
						are kept; every ignored file is deleted, including the ones listed as not build output.
					</span>
					<Button onClick={() => setConfirming(false)}>Cancel</Button>
					<Button variant="danger" onClick={removeAll}>
						Remove {removable().length}
					</Button>
				</Show>
			</div>
			<Show when={report()}>
				{(result) => (
					<div class={s.archivedReport}>
						<span>Removed {result().removed.length} archived checkouts.</span>
						<For each={result().failed}>
							{(failure) => (
								<span class={s.archivedBlocked}>
									{failure.path ? `${failure.path}: ` : ""}
									{failure.error}
								</span>
							)}
						</For>
					</div>
				)}
			</Show>
			<Show when={archives()?.length === 0}>
				<div class={s.empty}>No archived worktrees.</div>
			</Show>
			<For each={archives() ?? []}>
				{(repo) => (
					<For each={repo.checkouts}>
						{(checkout) => (
							<div class={s.archivedRow}>
								<span class={s.repo}>{repo.repoName}</span>
								<div class={s.branchCell}>
									<span class={s.branch}>{checkout.branch ?? checkout.name}</span>
									<span class={s.worktreePath}>{checkout.path}</span>
									<For each={checkout.status}>{(line) => <span class={s.archivedStatus}>{line}</span>}</For>
									<Show when={checkout.non_build_ignored_entries > 0}>
										<span class={s.archivedBlocked}>
											Ignored files that are not build output ({checkout.non_build_ignored_entries}):{" "}
											{checkout.non_build_ignored.join(", ")}
										</span>
									</Show>
									<Show when={checkout.cow_clone_ignored_entries > 0}>
										<span class={s.archivedStatus}>
											Unmodified copy-on-write clones, no data of their own ({checkout.cow_clone_ignored_entries}):{" "}
											{checkout.cow_clone_ignored.join(", ")}
										</span>
									</Show>
									<Show when={checkout.identical_to_main_ignored_entries > 0}>
										<span class={s.archivedStatus}>
											Identical to the main checkout, no data of their own ({checkout.identical_to_main_ignored_entries}
											): {checkout.identical_to_main_ignored.join(", ")}
										</span>
									</Show>
									<Show when={checkout.blocked}>
										{(reason) => <span class={s.archivedBlocked}>Kept: {reason()}</span>}
									</Show>
								</div>
								<span class={s.timestamp}>{formatSize(checkout.size_bytes)}</span>
							</div>
						)}
					</For>
				)}
			</For>
		</div>
	);
};
