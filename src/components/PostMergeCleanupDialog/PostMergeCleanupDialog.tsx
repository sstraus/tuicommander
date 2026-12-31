import { type Component, createSignal, For, Show } from "solid-js";
import { registerModal } from "../../stores/modalStack";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";
import { Select } from "../ui/Select";
import s from "./PostMergeCleanupDialog.module.css";

export type StepId = "worktree" | "switch" | "pull" | "delete-local" | "delete-remote";
export type StepStatus = "pending" | "running" | "success" | "error" | "skipped";

export interface CleanupStep {
	id: StepId;
	label: string;
	checked: boolean;
	disabled?: boolean;
}

export interface PostMergeCleanupDialogProps {
	branchName: string;
	baseBranch: string;
	repoPath: string;
	isOnBaseBranch: boolean;
	isDefaultBranch: boolean;
	hasTerminals: boolean;
	/** Fork pull request: the head branch name belongs to the fork, so no remote deletion is offered */
	isCrossRepository?: boolean;
	/** Base repo working directory has uncommitted changes — the "switch" step stashes them */
	hasDirtyFiles?: boolean;
	/** The branch's own worktree has uncommitted changes — archiving or deleting it destroys them */
	worktreeDirty?: boolean;
	/** Backend removal preview, including branch history and live sessions. */
	removalWarnings?: string[];
	submoduleUnpushedCommits?: Array<{ path: string; count: number }>;
	onExecute: (steps: CleanupStep[], options?: { unstash?: boolean }) => void;
	onSkip: () => void;
	/** When true, checkboxes and buttons are disabled */
	executing?: boolean;
	/** Per-step status overrides (driven by the execution hook) */
	stepStatuses?: Partial<Record<StepId, StepStatus>>;
	/** Per-step error messages */
	stepErrors?: Partial<Record<StepId, string>>;
	/** Per-step info notes (e.g. "worktree kept with detached HEAD") */
	stepNotes?: Partial<Record<StepId, string>>;
	/** When set, adds a worktree archive/delete step as the first step */
	worktreeAction?: "archive" | "delete";
	/** Called when the user toggles between archive/delete for the worktree step */
	onWorktreeActionChange?: (action: "archive" | "delete") => void;
}

const STATUS_ICONS: Record<StepStatus, string> = {
	pending: "",
	running: "\u25CF", // filled circle
	success: "\u2713", // checkmark
	error: "\u2717", // cross
	skipped: "\u2013", // en dash
};

function buildInitialSteps(
	baseBranch: string,
	isOnBaseBranch: boolean,
	isDefaultBranch: boolean,
	worktreeAction?: "archive" | "delete",
	isCrossRepository?: boolean,
): CleanupStep[] {
	const steps: CleanupStep[] = [];

	if (worktreeAction) {
		steps.push({
			id: "worktree",
			label: worktreeAction === "archive" ? "Archive worktree" : "Delete worktree",
			checked: true,
		});
	}

	steps.push(
		{
			id: "switch",
			label: `Switch to ${baseBranch}`,
			checked: !isOnBaseBranch,
		},
		{
			id: "pull",
			label: `Pull ${baseBranch} (ff-only)`,
			checked: !isOnBaseBranch,
		},
		{
			id: "delete-local",
			label: "Delete local branch",
			checked: !isDefaultBranch,
			disabled: isDefaultBranch,
		},
	);
	if (!isCrossRepository) steps.push({ id: "delete-remote", label: "Delete remote branch", checked: true });

	return steps;
}

export const PostMergeCleanupDialog: Component<PostMergeCleanupDialogProps> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	const [steps, setSteps] = createSignal<CleanupStep[]>(
		buildInitialSteps(
			props.baseBranch,
			props.isOnBaseBranch,
			props.isDefaultBranch,
			props.worktreeAction,
			props.isCrossRepository,
		),
	);
	const [unstash, setUnstash] = createSignal(false);

	const toggleStep = (id: StepId) => {
		if (props.executing) return;
		setSteps((prev) =>
			prev.map((step) => (step.id === id && !step.disabled ? { ...step, checked: !step.checked } : step)),
		);
	};

	const handleExecute = () => {
		props.onExecute(steps(), { unstash: unstash() });
	};

	// Dismissal is ignored while steps run: the Skip button is disabled then, and Escape
	// or an overlay click must not unmount the dialog under the running steps.
	const dismiss = () => {
		if (!props.executing) props.onSkip();
	};

	// Escape-to-close is handled centrally (stores/modalStack): registering routes
	// Escape to dismiss AND stops it reaching the terminal underneath.
	registerModal(dismiss, () => modalRoot);

	return (
		<div class={d.overlay} onClick={dismiss}>
			<div ref={modalRoot} class={d.popover} onClick={(e) => e.stopPropagation()}>
				<div class={d.header}>
					<h4>Post-merge cleanup</h4>
				</div>
				<div class={d.body}>
					<p class={s.subtitle}>
						<code>{props.branchName}</code> merged into <code>{props.baseBranch}</code>
					</p>
					<ul class={s.stepList}>
						<For each={steps()}>
							{(step) => {
								const status = () => props.stepStatuses?.[step.id] ?? "pending";
								const error = () => props.stepErrors?.[step.id];
								const note = () => props.stepNotes?.[step.id];
								return (
									<li>
										<div class={s.step}>
											<label class={step.disabled ? s.disabled : undefined}>
												<input
													type="checkbox"
													data-testid={`step-check-${step.id}`}
													checked={step.checked}
													disabled={step.disabled || !!props.executing}
													onChange={() => toggleStep(step.id)}
												/>
												<Show
													when={step.id === "worktree" && props.onWorktreeActionChange}
													fallback={<span data-testid={`step-label-${step.id}`}>{step.label}</span>}
												>
													<Select
														data-testid={`step-label-${step.id}`}
														class={s.worktreeSelect}
														value={props.worktreeAction}
														disabled={!!props.executing}
														onChange={(e) => {
															const action = e.currentTarget.value as "archive" | "delete";
															props.onWorktreeActionChange?.(action);
															setSteps((prev) =>
																prev.map((st) =>
																	st.id === "worktree"
																		? { ...st, label: action === "archive" ? "Archive worktree" : "Delete worktree" }
																		: st,
																),
															);
														}}
														onClick={(e) => e.stopPropagation()}
													>
														<option value="archive">Archive worktree</option>
														<option value="delete">Delete worktree</option>
													</Select>
												</Show>
											</label>
											<Show when={status() !== "pending"}>
												<span class={`${s.stepStatus} ${s[status()]}`} data-testid={`step-status-${step.id}`}>
													{STATUS_ICONS[status()]}
												</span>
											</Show>
										</div>
										<Show when={step.id === "worktree" && step.checked && props.removalWarnings?.length}>
											<div class={s.dirtyWarning} data-testid="worktree-removal-warnings">
												<For each={props.removalWarnings}>{(warning) => <div>{warning}</div>}</For>
											</div>
										</Show>
										<Show when={step.id === "worktree" && step.checked && props.worktreeDirty}>
											<div class={s.dirtyWarning} data-testid="worktree-dirty-warning">
												{props.worktreeAction === "delete"
													? `The ${props.branchName} worktree has uncommitted changes. Deleting it removes the directory — that work is lost.`
													: `The ${props.branchName} worktree has uncommitted changes. They move to __archived/ with it.`}
												<For each={props.submoduleUnpushedCommits ?? []}>
													{(entry) => (
														<div>
															{entry.path}: {entry.count} commits not on a remote-tracking branch
														</div>
													)}
												</For>
											</div>
										</Show>
										<Show when={step.id === "switch" && step.checked && props.hasDirtyFiles}>
											<div class={s.dirtyWarning} data-testid="dirty-warning">
												Uncommitted changes will be stashed before switching.
												<label class={s.unstashOption}>
													<input
														type="checkbox"
														data-testid="unstash-check"
														checked={unstash()}
														disabled={!!props.executing}
														onChange={() => setUnstash((v) => !v)}
													/>
													<span>Unstash after switch</span>
												</label>
											</div>
										</Show>
										<Show when={error()}>
											<div class={s.stepError} data-testid={`step-error-${step.id}`}>
												{error()}
											</div>
										</Show>
										<Show when={note()}>
											<div class={s.stepNote} data-testid={`step-note-${step.id}`}>
												{note()}
											</div>
										</Show>
									</li>
								);
							}}
						</For>
					</ul>
				</div>
				<div class={d.actions}>
					<Button class={d.cancelBtn} data-testid="skip-btn" onClick={props.onSkip} disabled={!!props.executing}>
						Skip
					</Button>
					<Button
						variant="primary"
						class={d.primaryBtn}
						data-testid="execute-btn"
						onClick={handleExecute}
						disabled={!!props.executing}
					>
						Execute
					</Button>
				</div>
			</div>
		</div>
	);
};
