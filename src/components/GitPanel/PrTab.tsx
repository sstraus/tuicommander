import { type Component, createEffect, createMemo, createResource, createSignal, onCleanup, Show } from "solid-js";
import type { AgentType } from "../../agents";
import { closeCleanupTerminals, usePostMergeCleanup } from "../../hooks/usePostMergeCleanup";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { openTaskConversation } from "../../services/taskNavigation";
import { agentConfigsStore } from "../../stores/agentConfigs";
import { appLogger } from "../../stores/appLogger";
import { editorTabsStore } from "../../stores/editorTabs";
import { githubStore } from "../../stores/github";
import { mdTabsStore } from "../../stores/mdTabs";
import { focusedBranch, prTabStore } from "../../stores/prTab";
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
import { relativeTime } from "../../utils/time";
import { PostMergeCleanupDialog } from "../PostMergeCleanupDialog/PostMergeCleanupDialog";
import { ciAutoHealMenuItem } from "../PrDetailPopover/ciAutoHeal";
import { PrDetailContent } from "../PrDetailPopover/PrDetailContent";
import pd from "../PrDetailPopover/PrDetailPopover.module.css";
import type { ReviewThread } from "../PrDiffTab/reviewThreads";
import { canMergePr, effectiveMergeMethod } from "../Sidebar/RepoSection";
import { PanelToolbar, ToolbarIcons } from "../shared/PanelToolbar";
import { createWorkItemPreview } from "../shared/WorkItemPreview";
import { createNewComments, isNewSince } from "../shared/workItemVisit";
import { Button } from "../ui/Button";
import { GatewayNotice } from "../ui/GatewayNotice";
import { PanelSection } from "../ui/PanelSection";
import { PrComposer } from "./PrComposer";
import { entryComment, isConversation, PrConversation } from "./PrConversation";
import s from "./PrTab.module.css";
import { PrThreadList } from "./PrThreadList";
import type { ConversationView } from "./prConversationView";
import { applyThreadSuggestion, sendThreadToAgent } from "./prThreadActions";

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

const STATE_CLASSES: Record<string, string> = {
	open: pd.open,
	merged: pd.merged,
	closed: pd.closed,
	draft: pd.draft,
};

export type ReviewPrFn = (repoPath: string, branch: string, command: string) => void;

export interface PrTabProps {
	/** Canonical repo path of the focused worktree; null while the panel is hidden. */
	repoPath: string | null;
	/** Filesystem root of the focused worktree. */
	fsRoot?: string | null;
	/** Called by the Review action with the interpolated review command. */
	onReview?: ReviewPrFn;
}

/** "Threads read 19 s ago": polling is 60-300 s, so the age of the copy is shown. */
const Freshness: Component<{ readAt: number | null; loading: boolean }> = (props) => {
	const [now, setNow] = createSignal(Date.now());
	const timer = setInterval(() => setNow(Date.now()), 10_000);
	onCleanup(() => clearInterval(timer));
	return (
		<div class={s.freshness} data-testid="pr-tab-freshness">
			{props.loading
				? t("prTab.reading", "Reading threads…")
				: props.readAt === null
					? t("prTab.notRead", "Threads not read yet")
					: t("prTab.readAgo", "Threads read {age} · re-read when the PR status changes", {
							age: relativeTime(new Date(Math.min(props.readAt, now())).toISOString()),
						})}
		</div>
	);
};

/** Where `branch` is checked out: its worktree, else the repository root. */
function checkoutOf(repoPath: string, branch: string): string {
	const workspaceId = repositoriesStore.workspaceIdOnBranch(repoPath, branch);
	const workspace = workspaceId ? repositoriesStore.get(repoPath)?.workspaces[workspaceId] : undefined;
	return workspace?.worktreePath || repoPath;
}

/** The git panel PR tab: the one PR detail view of the app. */
export const PrTab: Component<PrTabProps> = (props) => {
	// A pin from another surface holds until the focused worktree changes. A hidden panel
	// passes a null repoPath: that is not a focus change, so it neither unpins nor resets.
	let lastFocus: string | null = null;
	createEffect(() => {
		if (!props.repoPath) return;
		const focus = `${props.repoPath}\n${props.fsRoot ?? ""}`;
		if (lastFocus !== null && lastFocus !== focus) prTabStore.unpin();
		lastFocus = focus;
	});

	const focused = () => (props.repoPath ? focusedBranch(props.repoPath, props.fsRoot) : null);
	const target = createMemo(() => prTabStore.resolve(props.repoPath, props.fsRoot));
	const isFocused = () => {
		const tg = target();
		return !!tg && tg.repoPath === props.repoPath && tg.branch === focused();
	};
	const prData = () => {
		const tg = target();
		return tg ? githubStore.getBranchPrData(tg.repoPath, tg.branch) : null;
	};
	const hasRemote = () => {
		const tg = target();
		return tg ? githubStore.getRemoteStatus(tg.repoPath)?.has_remote !== false : true;
	};

	return (
		<div class={s.tab} data-testid="pr-tab">
			<Show when={target()} fallback={<div class={s.emptyState}>{t("prTab.noBranch", "No branch is focused.")}</div>}>
				{(tg) => (
					<Show
						when={prData()}
						fallback={
							<div class={s.emptyState} data-testid="pr-tab-empty">
								<Show
									when={hasRemote()}
									fallback={t("prTab.noRemote", "This repository has no GitHub remote, so it has no pull requests.")}
								>
									<strong>{t("prTab.noPr", "No pull request for this branch")}</strong>
									<span class={s.branchName}>{tg().branch}</span>
								</Show>
							</div>
						}
					>
						<PrView
							repoPath={tg().repoPath}
							branch={tg().branch}
							focused={isFocused()}
							fsRoot={isFocused() ? props.fsRoot || tg().repoPath : checkoutOf(tg().repoPath, tg().branch)}
							onReview={props.onReview}
						/>
					</Show>
				)}
			</Show>
		</div>
	);
};

interface PrViewProps {
	repoPath: string;
	branch: string;
	/** False when another surface pinned a branch that is not the focused one. */
	focused: boolean;
	/** Checkout of the branch: thread jumps open files there. */
	fsRoot: string;
	onReview?: ReviewPrFn;
}

const PrView: Component<PrViewProps> = (props) => {
	const prData = () => githubStore.getBranchPrData(props.repoPath, props.branch);
	const [diffLoading, setDiffLoading] = createSignal(false);
	const [merging, setMerging] = createSignal(false);
	const [mergeError, setMergeError] = createSignal<string | null>(null);
	const [cleanupCtx, setCleanupCtx] = createSignal<{
		branchName: string;
		baseBranch: string;
		hasDirtyFiles: boolean;
		isCrossRepository: boolean;
	} | null>(null);

	const session = createMemo(() => {
		const pr = prData();
		return pr ? prTabStore.sessionFor(props.repoPath, pr.number) : null;
	});
	// Threads are read by the git panel's PR watch (createPrWatch), not on mount.

	const applySuggestion = (thread: ReviewThread) => applyThreadSuggestion(props.fsRoot, thread);

	// Description and conversation: one work-item read shared with PrDetailContent.
	const preview = createWorkItemPreview(() => prData()?.url || undefined);
	preview.load();
	const conversationEntries = () => {
		const value = preview.result();
		return value && "detail" in value ? value.detail.comments.entries.filter(isConversation) : [];
	};
	const newComments = createNewComments(
		() => prData()?.url || undefined,
		() => conversationEntries().length,
	);
	// Bots, their advertised commands and the reply grouping, parsed by the backend from the loaded bodies.
	const [conversationView] = createResource(
		() => {
			const list = conversationEntries();
			return list.length > 0 ? list : null;
		},
		(list) =>
			invoke<ConversationView>("pr_conversation_view", {
				comments: list.flatMap((entry) => {
					const c = entryComment(entry);
					return c
						? [{ id: c.id, login: c.author.name, bot: c.author.bot, body: c.body, createdAt: c.createdAt, url: c.url }]
						: [];
				}),
			}).catch((e) => {
				appLogger.warn("github", "Failed to read the PR conversation bots", { error: String(e) });
				return null;
			}),
	);
	const conversationSummary = () => {
		const total = conversationEntries().length;
		const since = newComments().sinceMs;
		const fresh = conversationEntries().filter((e) => isNewSince(entryComment(e)?.createdAt ?? "", since)).length;
		return fresh > 0
			? t("prTab.conversationNew", "{total} · {fresh} new", { total: String(total), fresh: String(fresh) })
			: String(total);
	};

	/** The "review" run config of the agent detected on the branch, interpolated for this PR. */
	const reviewCommand = createMemo(() => {
		if (!props.onReview) return null;
		const p = prData();
		if (!p || p.state === "merged" || p.state === "closed") return null;
		const repo = repositoriesStore.get(props.repoPath);
		const workspaceId = repositoriesStore.workspaceIdOnBranch(props.repoPath, props.branch);
		const branch = workspaceId ? repo?.workspaces[workspaceId] : undefined;
		if (!branch?.terminals?.length) return null;
		let agentType: AgentType | null = null;
		for (const termId of branch.terminals) {
			const term = terminalsStore.get(termId);
			if (term?.agentType) {
				agentType = term.agentType;
				break;
			}
		}
		if (!agentType) return null;
		const reviewCfg = agentConfigsStore.getRunConfigs(agentType).find((c) => c.name.toLowerCase() === "review");
		if (!reviewCfg) return null;
		const vars = {
			pr_number: String(p.number),
			branch: props.branch,
			base_branch: p.base_ref_name ?? "",
			repo: extractGithubRepo(p.url) ?? "",
			pr_url: p.url ?? "",
		};
		return { agentType, command: reviewCfg.command, args: reviewCfg.args, vars };
	});

	const runReview = async () => {
		const launch = reviewCommand();
		if (!launch || !props.onReview) return;
		// PR-controlled values (branch names) reach a shell: quote them in the backend.
		const args = (
			await Promise.all(
				launch.args.map((a) =>
					invoke<string>("process_prompt_content_shell_safe", { content: a, variables: launch.vars }),
				),
			)
		).join(" ");
		const command = await prepareAgentLaunchCommand(
			`${launch.command}${args ? ` ${args}` : ""}`,
			null,
			launch.agentType,
			props.repoPath,
		);
		props.onReview(props.repoPath, props.branch, command);
	};

	const isOnBaseBranch = () => {
		const ctx = cleanupCtx();
		return !!ctx && repositoriesStore.get(props.repoPath)?.activeWorkspaceId === ctx.baseBranch;
	};
	const hasTerminals = () => {
		const ctx = cleanupCtx();
		if (!ctx) return false;
		const workspaceId = repositoriesStore.workspaceIdOnBranch(props.repoPath, ctx.branchName);
		const branch = workspaceId ? repositoriesStore.get(props.repoPath)?.workspaces[workspaceId] : undefined;
		return (branch?.terminals?.length ?? 0) > 0;
	};
	const {
		executing: cleanupExecuting,
		stepStatuses: cleanupStepStatuses,
		stepErrors: cleanupStepErrors,
		stepNotes: cleanupStepNotes,
		execute: handleCleanupExecute,
	} = usePostMergeCleanup(
		() => {
			const ctx = cleanupCtx();
			return ctx
				? {
						...ctx,
						repoPath: props.repoPath,
						workspaceId: repositoriesStore.workspaceIdOnBranch(props.repoPath, ctx.branchName) ?? ctx.branchName,
						closeTerminalsForBranch: closeCleanupTerminals,
					}
				: null;
		},
		() => setCleanupCtx(null),
	);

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
				if (!isAlreadyMerged(mergeErr)) throw mergeErr;
				appLogger.info("github", `PR #${pr.number} was already merged — proceeding to cleanup`);
			}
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
			setCleanupCtx({
				branchName: props.branch,
				baseBranch: pr.base_ref_name || "main",
				hasDirtyFiles,
				isCrossRepository: pr.is_cross_repository,
			});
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
		const method = pr ? effectiveMergeMethod(pr, preferredMergeStrategy(props.repoPath)) : "merge";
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

	const stateClass = () => {
		if (prData()?.is_draft) return "draft";
		const state = prData()?.state?.toUpperCase();
		return state === "MERGED" ? "merged" : state === "CLOSED" ? "closed" : "open";
	};

	return (
		<Show when={prData()}>
			{(pr) => (
				<>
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
								onSkip={() => setCleanupCtx(null)}
								executing={cleanupExecuting()}
								stepStatuses={cleanupStepStatuses()}
								stepErrors={cleanupStepErrors()}
								stepNotes={cleanupStepNotes()}
							/>
						)}
					</Show>
					<div class={s.header}>
						<span class={cx(pd.stateBadge, STATE_CLASSES[stateClass()])}>
							{pr().is_draft ? t("prTab.draft", "Draft") : pr().state}
						</span>
						<span class={s.title} title={pr().title}>
							{pr().title}
						</span>
						<button
							type="button"
							class={s.number}
							data-control-layout="row"
							onClick={() => pr().url && handleOpenUrl(pr().url)}
							title={t("prDetail.openOnGithub", "Open on GitHub")}
						>
							#{pr().number}
						</button>
					</div>
					<Show when={!props.focused}>
						<div class={s.pinned} data-testid="pr-tab-pinned">
							{t("prTab.otherBranch", "Branch {branch}, not the focused one", { branch: props.branch })}
							<button type="button" class={s.link} data-control-layout="row" onClick={() => prTabStore.unpin()}>
								{t("prTab.showFocused", "Show focused")}
							</button>
						</div>
					</Show>
					<div class={s.body}>
						<PrDetailContent
							repoPath={props.repoPath}
							branch={props.branch}
							onMerge={canMergePr(pr()) ? () => void handleMerge() : undefined}
							merging={merging()}
							mergeLabel={mergeLabel()}
							preview={preview}
							leadSections={
								<>
									<Show when={session()}>
										{(current) => (
											<PanelSection
												title={t("prDetail.threads", "Threads")}
												summary={t("prTab.threadsSummary", "{open} open, {resolved} resolved", {
													open: String(
														current()
															.threads()
															.filter((x) => !x.isResolved).length,
													),
													resolved: String(
														current()
															.threads()
															.filter((x) => x.isResolved).length,
													),
												})}
												autoOpen
												actions={
													<Button
														type="button"
														size="compact"
														variant="ghost"
														disabled={current().loading()}
														onClick={() => void current().refresh()}
														title={t("prTab.refreshThreads", "Read the threads again")}
													>
														{t("prTab.refresh", "Refresh")}
													</Button>
												}
											>
												<Freshness readAt={current().readAt?.() ?? null} loading={current().loading()} />
												<PrThreadList
													session={current()}
													viewer={githubStore.state.viewerLogin}
													prAuthor={pr().author || null}
													onOpenFile={(path, line) =>
														editorTabsStore.add(props.repoPath, path, line ?? undefined, { fsRoot: props.fsRoot })
													}
													onOpenDiff={() => void handleViewDiff()}
													onApplySuggestion={applySuggestion}
													onSendToAgent={sendThreadToAgent}
												/>
											</PanelSection>
										)}
									</Show>
									<PanelSection
										title={t("prTab.conversation", "Conversation")}
										summary={conversationSummary()}
										autoOpen
										onOpen={preview.load}
									>
										<PrConversation
											repoPath={props.repoPath}
											preview={preview}
											view={conversationView() ?? null}
											viewer={githubStore.state.viewerLogin}
											newSince={newComments().sinceMs}
											onOpenAll={() => void openTaskConversation(pr().url)}
										/>
									</PanelSection>
								</>
							}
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
													onClick: () => void runReview(),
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
								<div class={pd.errorMsg}>
									<Show when={parseLimitError(mergeError())} fallback={mergeError()}>
										{(limit) => <GatewayNotice limit={{ until: limit().retry_at }} />}
									</Show>
								</div>
							</Show>
						</PrDetailContent>
					</div>
					<PrComposer
						repoPath={props.repoPath}
						prNumber={pr().number}
						preview={preview}
						view={conversationView() ?? null}
					/>
				</>
			)}
		</Show>
	);
};
