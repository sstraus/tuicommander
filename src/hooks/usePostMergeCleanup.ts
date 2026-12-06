import { type Accessor, createSignal, onCleanup, type Setter } from "solid-js";
import type { CleanupStep, StepId, StepStatus } from "../components/PostMergeCleanupDialog/PostMergeCleanupDialog";
import { invoke } from "../invoke";
import { appLogger } from "../stores/appLogger";
import { repositoriesStore } from "../stores/repositories";
import { closeWorktreeTerminals, removeWorktreeWorkspace } from "../stores/terminalOwnership";

export interface CleanupConfig {
	repoPath: string;
	workspaceId: string;
	branchName: string;
	isCrossRepository?: boolean;
	baseBranch: string;
	steps: { id: StepId; checked: boolean }[];
	onStepStart: (id: StepId) => void;
	onStepDone: (id: StepId, result: "success" | "error", error?: string) => void;
	onStepNote?: (id: StepId, note: string) => void;
	closeTerminalsForBranch?: (repoPath: string, workspaceId: string) => Promise<void>;
	worktreeAction?: "archive" | "delete";
	worktreeDirty?: boolean;
	worktreeFingerprint?: string;
	unstash?: boolean;
}

interface StepReport {
	id: StepId;
	error: string | null;
	note: string | null;
}

/** Render the one backend step report; no client owns Git commands or policy. */
export async function executeCleanup(config: CleanupConfig): Promise<boolean> {
	const { repoPath, workspaceId, branchName, baseBranch } = config;
	const selected = config.steps.filter(
		(step) => step.checked && !(step.id === "delete-remote" && config.isCrossRepository),
	);
	const keepWorktree = config.steps.some((step) => step.id === "worktree" && !step.checked);
	if (selected.length === 0 && !keepWorktree) return true;
	if (selected[0]) config.onStepStart(selected[0].id);
	try {
		const reports = await invoke<StepReport[]>("post_merge_cleanup", {
			request: {
				repoPath,
				workspaceId,
				branchName,
				baseBranch,
				steps: selected.map((step) => step.id),
				keepWorktree,
				isCrossRepository: config.isCrossRepository ?? false,
				worktreeAction: config.worktreeAction,
				worktreeDirty: config.worktreeDirty ?? false,
				worktreeFingerprint: config.worktreeFingerprint,
				unstash: config.unstash ?? false,
			},
		});
		for (const [index, report] of reports.entries()) {
			if (index > 0) config.onStepStart(report.id);
			if (report.note) config.onStepNote?.(report.id, report.note);
			config.onStepDone(report.id, report.error ? "error" : "success", report.error ?? undefined);
			if (report.id === "delete-local" && !report.error) {
				await config.closeTerminalsForBranch?.(repoPath, workspaceId);
				if (!config.steps.some((step) => step.id === "worktree" && !step.checked))
					removeWorktreeWorkspace(repoPath, workspaceId);
			}
		}
		repositoriesStore.bumpGitRevision(repoPath);
		return reports.length === selected.length && reports.every((report) => !report.error);
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		config.onStepDone(selected[0]?.id ?? "worktree", "error", message);
		appLogger.error("git", "Post-merge cleanup failed", error);
		return false;
	}
}

type CleanupContext = Omit<CleanupConfig, "steps" | "unstash" | "onStepStart" | "onStepDone" | "onStepNote">;

/** Shared by the app, PR detail and sidebar: only context and dismissal differ. */
export function usePostMergeCleanup(context: Accessor<CleanupContext | null>, dismiss: () => void) {
	const [executing, setExecuting] = createSignal(false);
	const [stepStatuses, setStepStatuses] = createSignal<Partial<Record<StepId, StepStatus>>>({});
	const [stepErrors, setStepErrors] = createSignal<Partial<Record<StepId, string>>>({});
	const [stepNotes, setStepNotes] = createSignal<Partial<Record<StepId, string>>>({});
	let timer: ReturnType<typeof setTimeout> | undefined;
	onCleanup(() => clearTimeout(timer));
	const setStep = <T>(set: Setter<Partial<Record<StepId, T>>>, id: StepId, value: T) =>
		set((previous) => ({ ...previous, [id]: value }));
	const execute = async (steps: CleanupStep[], options?: { unstash?: boolean }) => {
		const config = context();
		if (!config || executing()) return;
		clearTimeout(timer);
		setExecuting(true);
		setStepStatuses({});
		setStepErrors({});
		setStepNotes({});
		const cleaned = await executeCleanup({
			...config,
			steps,
			unstash: options?.unstash,
			onStepStart: (id) => setStep(setStepStatuses, id, "running"),
			onStepDone: (id, result, error) => {
				setStep(setStepStatuses, id, result);
				if (error) setStep(setStepErrors, id, error);
			},
			onStepNote: (id, note) => setStep(setStepNotes, id, note),
		});
		setExecuting(false);
		if (cleaned) timer = setTimeout(dismiss, 600);
	};
	return { executing, stepStatuses, stepErrors, stepNotes, execute };
}

/** Remove dead panes after the backend has closed the sessions. */
export async function closeCleanupTerminals(repoPath: string, workspaceId: string): Promise<void> {
	const path = repositoriesStore.get(repoPath)?.workspaces[workspaceId]?.worktreePath;
	if (path)
		await closeWorktreeTerminals(path, async (id) => {
			await invoke("close_pty", { sessionId: id, cleanupWorktree: false });
		});
}
