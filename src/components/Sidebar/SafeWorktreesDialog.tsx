import { type Component, createSignal, For, Show } from "solid-js";
import { invoke } from "../../invoke";
import { toastsStore } from "../../stores/toasts";
import { ConfirmDialog } from "../ConfirmDialog";

interface WorktreeRow {
	workspace_id: string;
	branch: string;
	path: string;
	reason: string;
}

type Candidate = WorktreeRow & { fingerprint: string };
export type SafeWorktreeSelection = Pick<Candidate, "workspace_id" | "fingerprint">;
export interface SafeWorktreesReport {
	candidates: Candidate[];
	kept: WorktreeRow[];
	removed: WorktreeRow[];
	failed: WorktreeRow[];
}

export async function removeSelectedWorktrees(repoPath: string, selected: SafeWorktreeSelection[]): Promise<void> {
	try {
		const result = await invoke<SafeWorktreesReport | null>("remove_safe_worktrees", { repoPath, selected });
		if (!result) return; // Native confirmation was dismissed.
		const messages = [
			...result.removed.map((row) => `Removed ${row.branch}${row.reason === "Removed" ? "" : `: ${row.reason}`}`),
			...result.failed.map((row) => `Could not remove ${row.branch}: ${row.reason}`),
		];
		toastsStore.add("Worktree cleanup", messages.join("\n"), result.failed.length ? "warn" : "info");
	} catch (error) {
		toastsStore.add("Worktree cleanup failed", String(error), "error");
	}
}

export const SafeWorktreesDialog: Component<{
	preview: SafeWorktreesReport;
	onClose: () => void;
	onRemove: (selected: SafeWorktreeSelection[]) => void;
}> = (props) => {
	const [excluded, setExcluded] = createSignal(new Set<string>());
	const selected = () => props.preview.candidates.filter((row) => !excluded().has(row.workspace_id));
	return (
		<ConfirmDialog
			visible
			title="Remove merged worktrees"
			message="Only selected worktrees will be removed. Each checkout is checked again before removal."
			defaultButton="cancel"
			confirmLabel={`Continue (${selected().length})`}
			confirmDisabled={selected().length === 0}
			onClose={props.onClose}
			onConfirm={() =>
				props.onRemove(selected().map(({ workspace_id, fingerprint }) => ({ workspace_id, fingerprint })))
			}
		>
			<ul>
				<For each={props.preview.candidates}>
					{(row) => (
						<li>
							<label>
								<input
									type="checkbox"
									checked={!excluded().has(row.workspace_id)}
									onChange={(event) => {
										const next = new Set(excluded());
										if (event.currentTarget.checked) next.delete(row.workspace_id);
										else next.add(row.workspace_id);
										setExcluded(next);
									}}
								/>{" "}
								<strong>{row.branch}</strong>
							</label>
							<div>{row.path}</div>
							<div>{row.reason}</div>
						</li>
					)}
				</For>
			</ul>
			<Show when={props.preview.kept.length > 0}>
				<strong>Kept</strong>
				<ul>
					<For each={props.preview.kept}>
						{(row) => (
							<li>
								<strong>{row.branch}</strong>
								<div>{row.path}</div>
								<div>{row.reason}</div>
							</li>
						)}
					</For>
				</ul>
			</Show>
		</ConfirmDialog>
	);
};
