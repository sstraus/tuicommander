import { type Component, createMemo, createSignal, onCleanup, onMount, Show } from "solid-js";
import type { AgentType } from "../../agents";
import { useOutsideDismiss } from "../../hooks/useOutsideDismiss";
import { executeCleanup } from "../../hooks/usePostMergeCleanup";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { agentConfigsStore } from "../../stores/agentConfigs";
import { appLogger } from "../../stores/appLogger";
import { githubStore } from "../../stores/github";
import { mdTabsStore } from "../../stores/mdTabs";
import { repoSettingsStore } from "../../stores/repoSettings";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { parseLimitError } from "../../transport/limitError";
import { cx } from "../../utils";
import { prepareAgentLaunchCommand } from "../../utils/agentSession";
import { handleOpenUrl } from "../../utils/openUrl";
import { isAlreadyMerged, mergeWithFallback } from "../../utils/prMerge";
import { preferredMergeStrategy } from "../../utils/prMergeStrategy";
import { getRepoTextColor } from "../../utils/repoColor";
import {
	type CleanupStep,
	PostMergeCleanupDialog,
	type StepId,
	type StepStatus,
} from "../PostMergeCleanupDialog/PostMergeCleanupDialog";
import { canMergePr, effectiveMergeMethod } from "../Sidebar/RepoSection";
import { PanelToolbar, ToolbarIcons } from "../shared/PanelToolbar";
import { Button } from "../ui/Button";
import { GatewayNotice } from "../ui/GatewayNotice";
import { ciAutoHealMenuItem } from "./ciAutoHeal";
import { PrDetailContent } from "./PrDetailContent";
import s from "./PrDetailPopover.module.css";

/** Extract "owner/repo" from a GitHub PR URL, e.g. https://github.com/owner/repo/pull/67 */
function extractGithubRepo(url: string): string | null {
	try {
		const parts = new URL(url).pathname.split("/").filter(Boolean);
		if (parts.length >= 2) return `${parts[0]}/${parts[1]}`;
	} catch {
		/* ignore malformed URL */
	}
	return null;
}

/** Map backend PR state strings to CSS module classes */
const STATE_CLASSES: Record<string, string> = {
	open: s.open,
	merged: s.merged,
	closed: s.closed,
	draft: s.draft,
};

export interface PrDetailPopoverProps {
	repoPath: string;
	branch: string;
	onClose: () => void;
	/** Anchor to top-right (toolbar) or bottom-right (status bar, default) */
	anchor?: "top" | "bottom";
	/** Called when user clicks "Review" — provides the interpolated command string */
	onReview?: (repoPath: string, branch: string, command: string) => void;
}

/** Rich PR detail popover showing PR metadata, diff stats, and CI checks */
export const PrDetailPopover: Component<PrDetailPopoverProps> = (props) => {
	const prData = () => githubStore.getBranchPrData(props.repoPath, props.branch);
	const [diffLoading, setDiffLoading] = createSignal(false);
	const [merging, setMerging] = createSignal(false);
	const [mergeError, setMergeError] = createSignal<string | null>(null);

	// Post-merge cleanup dialog state
	const [cleanupCtx, setCleanupCtx] = createSignal<{
		branchName: string;
		baseBranch: string;
		hasDirtyFiles: boolean;
		isCrossRepository: boolean;
	} | null>(null);
	const [cleanupExecuting, setCleanupExecuting] = createSignal(false);
	const [cleanupStepStatuses, setCleanupStepStatuses] = createSignal<Partial<Record<StepId, StepStatus>>>({});
	const [cleanupStepErrors, setCleanupStepErrors] = createSignal<Partial<Record<StepId, string>>>({});
	const [cleanupStepNotes, setCleanupStepNotes] = createSignal<Partial<Record<StepId, string>>>({});

	/** Find a "review" run config from the branch's detected agent type */
	const reviewCommand = createMemo(() => {
		if (!props.onReview) return null;
		const p = prData();
		if (!p || p.state === "merged" || p.state === "closed") return null;

		const repo = repositoriesStore.get(props.repoPath);
		const workspaceId = repositoriesStore.workspaceIdOnBranch(props.repoPath, props.branch);
		const branch = workspaceId ? repo?.workspaces[workspaceId] : undefined;
		if (!branch?.terminals?.length) return null;

		// Find first terminal with a detected agent
		let agentType: AgentType | null = null;
		for (const termId of branch.terminals) {
			const term = terminalsStore.get(termId);
			if (term?.agentType) {
				agentType = term.agentType;
				break;
			}
		}
		if (!agentType) return null;

		const configs = agentConfigsStore.getRunConfigs(agentType);
		const reviewCfg = configs.find((c) => c.name.toLowerCase() === "review");
		if (!reviewCfg) return null;

		// Build the interpolated command
		const vars = {
			pr_number: String(p.number),
			branch: props.branch,
			base_branch: p.base_ref_name ?? "",
			repo: extractGithubRepo(p.url) ?? "",
			pr_url: p.url ?? "",
		};
		return { agentType, command: reviewCfg.command, args: reviewCfg.args, vars };
	});

	const isOnBaseBranch = () => {
		const ctx = cleanupCtx();
		if (!ctx) return false;
		const repo = repositoriesStore.get(props.repoPath);
		return repo?.activeWorkspaceId === ctx.baseBranch;
	};

	const hasTerminals = () => {
		const ctx = cleanupCtx();
		if (!ctx) return false;
		const repo = repositoriesStore.get(props.repoPath);
		// The dialog context holds a branch (it came from a PR); the row it belongs
		// to comes from the single branch->id seam.
		const workspaceId = repositoriesStore.workspaceIdOnBranch(props.repoPath, ctx.branchName);
		const branch = workspaceId ? repo?.workspaces[workspaceId] : undefined;
		return (branch?.terminals?.length ?? 0) > 0;
	};

	/** Called by `executeCleanup`, which passes the workspace id it was given. */
	const closeTerminalsForBranch = async (repoPath: string, workspaceId: string) => {
		const repo = repositoriesStore.get(repoPath);
		const branch = repo?.workspaces[workspaceId];
		if (branch) {
			for (const termId of branch.terminals) {
				try {
					await invoke("close_pty", { sessionId: termId, cleanupWorktree: false });
				} catch (err) {
					appLogger.warn("git", `close_pty failed for terminal ${termId}`, err);
				}
			}
		}
	};

	const handleCleanupExecute = async (steps: CleanupStep[], options?: { unstash?: boolean }) => {
		const ctx = cleanupCtx();
		if (!ctx) return;
		setCleanupExecuting(true);
		setCleanupStepStatuses({});
		setCleanupStepErrors({});
		setCleanupStepNotes({});

		const cleaned = await executeCleanup({
			repoPath: props.repoPath,
			// A PR names its head branch, so the workspace is resolved through the
			// single documented branch->id seam; the id addresses the row and the
			// checkout, the branch stays the ref to delete.
			workspaceId: repositoriesStore.workspaceIdOnBranch(props.repoPath, ctx.branchName) ?? ctx.branchName,
			isCrossRepository: ctx.isCrossRepository,
			branchName: ctx.branchName,
			baseBranch: ctx.baseBranch,
			steps: steps.map((s) => ({ id: s.id, checked: s.checked })),
			closeTerminalsForBranch,
			unstash: options?.unstash,
			onStepStart: (id) => {
				setCleanupStepStatuses((prev) => ({ ...prev, [id]: "running" }));
			},
			onStepDone: (id, result, error) => {
				setCleanupStepStatuses((prev) => ({ ...prev, [id]: result }));
				if (error) setCleanupStepErrors((prev) => ({ ...prev, [id]: error }));
			},
			onStepNote: (id, note) => setCleanupStepNotes((prev) => ({ ...prev, [id]: note })),
		});

		setCleanupExecuting(false);
		// A failed step keeps the dialog open so its error stays visible; Skip dismisses it.
		if (!cleaned) return;
		// Auto-close after a short delay so user can see final statuses
		setTimeout(() => {
			setCleanupCtx(null);
			props.onClose();
		}, 600);
	};

	const handleCleanupSkip = () => {
		setCleanupCtx(null);
		props.onClose();
	};

	const handleMerge = async () => {
		const pr = prData();
		if (!pr) return;
		setMerging(true);
		setMergeError(null);
		try {
			const preferred = preferredMergeStrategy(props.repoPath);
			const startMethod = effectiveMergeMethod(pr, preferred);
			try {
				const usedMethod = await mergeWithFallback(props.repoPath, pr.number, startMethod, pr.head_ref_oid);
				// Persist the working method so future merges use it directly
				if (usedMethod !== preferred) {
					const repo = repositoriesStore.get(props.repoPath);
					repoSettingsStore.getOrCreate(props.repoPath, repo?.displayName ?? props.repoPath);
					repoSettingsStore.update(props.repoPath, { prMergeStrategy: usedMethod });
				}
				appLogger.info("github", `Merged PR #${pr.number} via ${usedMethod}`);
			} catch (mergeErr) {
				if (isAlreadyMerged(mergeErr)) {
					appLogger.info("github", `PR #${pr.number} was already merged — proceeding to cleanup`);
				} else {
					throw mergeErr;
				}
			}
			// Show cleanup dialog — pre-check dirty state for stash UX
			const baseBranch = pr.base_ref_name || "main";
			let hasDirtyFiles = false;
			try {
				const status = await invoke<{ stdout: string }>("run_git_command", {
					path: props.repoPath,
					args: ["status", "--porcelain"],
				});
				hasDirtyFiles = status.stdout.trim().length > 0;
			} catch {
				/* ignore — assume clean */
			}
			setCleanupCtx({ branchName: props.branch, baseBranch, hasDirtyFiles, isCrossRepository: pr.is_cross_repository });
			// Poll AFTER cleanup state is established — polling earlier could trigger
			// reactive store updates that attempt to close the popover before the
			// cleanup dialog is mounted.
			githubStore.pollRepo(props.repoPath);
		} catch (e) {
			setMergeError(String(e));
			appLogger.error("github", `Failed to merge PR #${pr.number}`, { error: String(e) });
		} finally {
			setMerging(false);
		}
	};

	const mergeLabel = () => {
		const pr = prData();
		if (!pr) return t("prDetail.merge", "Merge");
		const preferred = preferredMergeStrategy(props.repoPath);
		const method = effectiveMergeMethod(pr, preferred);
		if (method === "squash") return t("prDetail.mergeSquash", "Squash & Merge");
		if (method === "rebase") return t("prDetail.mergeRebase", "Rebase & Merge");
		return t("prDetail.merge", "Merge");
	};

	const handleViewDiff = async () => {
		const pr = prData();
		if (!pr) return;
		setDiffLoading(true);
		try {
			const { diff, headSha } = await invoke<{ diff: string; headSha: string }>("get_pr_diff", {
				repoPath: props.repoPath,
				prNumber: pr.number,
			});
			mdTabsStore.addPrDiff(props.repoPath, pr.number, pr.title, diff, headSha);
			props.onClose();
		} catch (e) {
			const msg = String(e);
			appLogger.error("github", `Failed to load PR #${pr.number} diff`, { error: msg });
			toastsStore.add(
				`PR #${pr.number} diff failed`,
				msg.includes("too_large") ? "Diff too large (>300 files)" : msg,
				"error",
			);
		} finally {
			setDiffLoading(false);
		}
	};

	const handleKeyDown = (e: KeyboardEvent) => {
		if (e.key === "Escape") {
			props.onClose();
		}
	};

	// Non-modal: see useOutsideDismiss. The cleanup dialog replaces the popover, so it is not an outside press.
	useOutsideDismiss({ inside: () => [popoverEl], onClose: props.onClose, enabled: () => !cleanupCtx() });

	// Flip to top-anchor when the bottom-anchored popover would overflow the
	// viewport top (clipping the repo/title header). Monotonic: only ever flips
	// to top, never back — avoids oscillation.
	const evaluateAnchor = () => {
		if (props.anchor || !popoverEl) return;
		if (popoverEl.getBoundingClientRect().top < 0) setFlippedTop(true);
	};

	onMount(() => {
		document.addEventListener("keydown", handleKeyDown);
		if (!props.anchor) {
			anchorFrame = requestAnimationFrame(evaluateAnchor);
			// CI check details and the AI-review section load/expand async after
			// mount, growing the popover; a one-shot mount measurement misses that
			// growth and lets the bottom-anchored top slide above the viewport.
			// Re-run the flip check whenever the popover resizes.
			resizeObs = new ResizeObserver(evaluateAnchor);
			resizeObs.observe(popoverEl!);
		}
	});

	onCleanup(() => {
		document.removeEventListener("keydown", handleKeyDown);
		if (anchorFrame !== undefined) cancelAnimationFrame(anchorFrame);
		resizeObs?.disconnect();
	});

	let popoverEl: HTMLDivElement | undefined;
	let resizeObs: ResizeObserver | undefined;
	let anchorFrame: number | undefined;
	const [flippedTop, setFlippedTop] = createSignal(false);

	const shouldAnchorTop = () => props.anchor === "top" || (!props.anchor && flippedTop());

	const repoColor = createMemo(() => getRepoTextColor(props.repoPath));

	const stateClass = () => {
		if (prData()?.is_draft) return "draft";
		const state = prData()?.state?.toUpperCase();
		switch (state) {
			case "MERGED":
				return "merged";
			case "CLOSED":
				return "closed";
			default:
				return "open";
		}
	};

	const stateLabel = () => {
		if (prData()?.is_draft) return "Draft";
		return prData()?.state || "";
	};

	return (
		<>
			{/* Post-merge cleanup dialog (replaces the popover after merge) */}
			<Show when={cleanupCtx()}>
				{(ctx) => (
					<PostMergeCleanupDialog
						branchName={ctx().branchName}
						baseBranch={ctx().baseBranch}
						repoPath={props.repoPath}
						isOnBaseBranch={isOnBaseBranch()}
						isDefaultBranch={false}
						hasTerminals={hasTerminals()}
						hasDirtyFiles={ctx().hasDirtyFiles}
						isCrossRepository={ctx().isCrossRepository}
						onExecute={handleCleanupExecute}
						onSkip={handleCleanupSkip}
						executing={cleanupExecuting()}
						stepStatuses={cleanupStepStatuses()}
						stepErrors={cleanupStepErrors()}
						stepNotes={cleanupStepNotes()}
					/>
				)}
			</Show>

			<Show when={!cleanupCtx()}>
				<div ref={popoverEl} class={cx(s.popover, shouldAnchorTop() && s.anchorTop)}>
					<Show
						when={prData()}
						fallback={
							<div class={s.empty}>
								{t("prDetail.noData", "No PR data available for")} {props.branch}
							</div>
						}
					>
						{(pr) => (
							<>
								{/* Repo label: GitHub owner/repo (from PR url) with optional repo color */}
								<div class={s.repo} style={repoColor() ? { color: repoColor() } : undefined}>
									{extractGithubRepo(pr().url) ??
										repositoriesStore.get(props.repoPath)?.displayName ??
										props.repoPath.split(/[\\/]/).pop()}
								</div>

								{/* Header: state badge + title + number */}
								<div class={s.header}>
									<span class={cx(s.stateBadge, STATE_CLASSES[stateClass()])}>{stateLabel()}</span>
									<span class={s.title}>{pr().title}</span>
									<span
										class={cx(s.number, s.link)}
										onClick={() => pr().url && handleOpenUrl(pr().url)}
										title={t("prDetail.openOnGithub", "Open on GitHub")}
									>
										#{pr().number}
									</span>
									<Button variant="ghost" class={s.close} onClick={props.onClose}>
										&times;
									</Button>
								</div>

								<div class={s.body}>
									{/* Shared body content: status pills, labels, meta, CI, checks, open link */}
									<PrDetailContent
										repoPath={props.repoPath}
										branch={props.branch}
										onConversationOpen={props.onClose}
										onMerge={canMergePr(pr()) ? () => handleMerge() : undefined}
										merging={merging()}
										mergeLabel={mergeLabel()}
									>
										<PanelToolbar
											menuLabel={t("sidebar.moreActions", "More actions")}
											actions={[
												{
													id: "diff",
													label: diffLoading() ? t("prDetail.loadingDiff", "Loading...") : t("sidebar.diff", "Diff"),
													icon: <ToolbarIcons.diff />,
													onClick: handleViewDiff,
													disabled: diffLoading(),
													tooltip: t("prDetail.viewDiff", "View Diff"),
												},
												...(reviewCommand()
													? [
															{
																id: "review",
																label: t("prDetail.review", "Review"),
																icon: <ToolbarIcons.tasks />,
																onClick: async () => {
																	const launch = reviewCommand();
																	if (launch && props.onReview) {
																		// PR-controlled values (branch names) reach a shell: quote them in the backend.
																		const args = (
																			await Promise.all(
																				launch.args.map((a) =>
																					invoke<string>("process_prompt_content_shell_safe", {
																						content: a,
																						variables: launch.vars,
																					}),
																				),
																			)
																		).join(" ");
																		const command = await prepareAgentLaunchCommand(
																			`${launch.command}${args ? " " + args : ""}`,
																			null,
																			launch.agentType,
																			props.repoPath,
																		);
																		props.onReview(props.repoPath, props.branch, command);
																		props.onClose();
																	}
																},
															},
														]
													: []),
												...(pr().url
													? [
															{
																id: "github",
																label: "GitHub",
																icon: <ToolbarIcons.external />,
																onClick: () => handleOpenUrl(pr().url),
																tooltip: t("prDetail.openOnGithub", "Open on GitHub"),
															},
														]
													: []),
											]}
											menu={[ciAutoHealMenuItem(props.repoPath, props.branch)]}
										/>
										<Show when={mergeError()}>
											<div class={s.errorMsg}>
												<Show when={parseLimitError(mergeError())} fallback={mergeError()}>
													{(limit) => <GatewayNotice limit={{ until: limit().retry_at }} />}
												</Show>
											</div>
										</Show>
									</PrDetailContent>
								</div>
							</>
						)}
					</Show>
				</div>
			</Show>
		</>
	);
};
