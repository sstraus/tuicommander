import { type Component, createResource, createSignal, For, lazy, Show, Suspense } from "solid-js";
import { invoke } from "../../invoke";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import { uiStore } from "../../stores/ui";
import type { ArchiveChecklist } from "../../stores/workspaceIdentity";
import { relativeTimeWithClock } from "../../utils/time";
import type { ChangedFile } from "../GitPanel/types";
import { Button } from "../ui/Button";

const DiffViewer = lazy(() => import("../ui/DiffViewer").then((module) => ({ default: module.DiffViewer })));

import s from "./ArchiveReview.module.css";

const Chevron = () => (
	<svg class={s.chevron} viewBox="0 0 16 16" aria-hidden="true" fill="currentColor">
		<path d="m6 3 5 5-5 5-1.2-1.2L8.6 8 4.8 4.2z" />
	</svg>
);

const FileReview: Component<{ file: ChangedFile; path: string; scope: string }> = (props) => {
	const [open, setOpen] = createSignal(false);
	const [diff] = createResource(
		() =>
			open()
				? { path: props.path, file: props.file.path, scope: props.scope, untracked: props.file.status === "?" }
				: false,
		(args) => invoke<string>("get_file_diff", args),
	);
	return (
		<>
			<button
				type="button"
				data-control-layout="row"
				class={s.file}
				aria-expanded={open()}
				aria-label={`Show diff of ${props.file.path}`}
				onClick={() => setOpen(!open())}
				title={props.file.path}
			>
				<span class={s.badge} data-status={props.file.status}>
					{props.file.status}
				</span>
				<span class={s.path}>{props.file.path}</span>
				<span class={s.stats}>
					<Show
						when={props.file.status !== "?"}
						fallback={
							<span>
								new · {props.file.additions} {props.file.additions === 1 ? "line" : "lines"}
							</span>
						}
					>
						<span class={s.add}>+{props.file.additions}</span> <span class={s.del}>−{props.file.deletions}</span>
					</Show>
				</span>
				<Chevron />
			</button>
			<Show when={open()}>
				<div class={s.diff}>
					<Show when={!diff.loading} fallback={<p class={s.notice}>Loading diff…</p>}>
						<Show when={!diff.error} fallback={<p class={s.error}>Unable to load diff: {String(diff.error)}</p>}>
							<Suspense fallback={<p class={s.notice}>Loading diff viewer…</p>}>
								<DiffViewer
									diff={diff() ?? ""}
									mode="unified"
									emptyMessage="No text diff (empty, binary or metadata-only file)."
								/>
							</Suspense>
						</Show>
					</Show>
				</div>
			</Show>
		</>
	);
};

const CommitReview: Component<{ commit: NonNullable<ArchiveChecklist["outside_commits"]>[number]; path: string }> = (
	props,
) => {
	const [open, setOpen] = createSignal(false);
	const [files] = createResource(
		() => (open() ? { path: props.path, scope: props.commit.hash } : false),
		(args) => invoke<ChangedFile[]>("get_changed_files", args),
	);
	return (
		<>
			<button
				type="button"
				data-control-layout="row"
				class={s.file}
				aria-expanded={open()}
				onClick={() => setOpen(!open())}
				title="Show files of this commit"
			>
				<span class={s.hash}>{props.commit.hash.slice(0, 7)}</span>
				<span class={s.path}>{props.commit.subject}</span>
				<Show when={props.commit.pushed === false}>
					<span class={s.tag}>not pushed</span>
				</Show>
				<span class={s.when}>{relativeTimeWithClock(props.commit.author_date)}</span>
				<Chevron />
			</button>
			<Show when={open()}>
				<div class={s.commitFiles}>
					<Show when={!files.loading} fallback={<p class={s.notice}>Loading files…</p>}>
						<Show when={!files.error} fallback={<p class={s.error}>Unable to load files: {String(files.error)}</p>}>
							<For each={files()}>
								{(file) => <FileReview path={props.path} file={file} scope={props.commit.hash} />}
							</For>
						</Show>
					</Show>
				</div>
			</Show>
		</>
	);
};

export const ArchiveReview: Component<{ checklist: ArchiveChecklist; workspaceName?: string; onClose: () => void }> = (
	props,
) => {
	const openGit = (tab: "changes" | "log") => {
		const checklist = props.checklist;
		if (!checklist.repo_path || !checklist.workspace_id) return;
		props.onClose();
		repositoriesStore.setActive(checklist.repo_path);
		repositoriesStore.setActiveWorkspace(checklist.repo_path, checklist.workspace_id);
		uiStore.openGitPanelOnTab(tab);
	};
	return (
		<>
			<p class={s.workspace}>{props.workspaceName}</p>
			<Show when={props.checklist.checkout_path}>
				<p class={s.context}>
					{props.checklist.repo_name} · {props.checklist.checkout_path}
				</p>
			</Show>
			<ul class={s.checks}>
				<For each={props.checklist.checks}>
					{(check) => {
						const [open, setOpen] = createSignal(false);
						const expandable = () =>
							!check.passed &&
							((check.kind === "files" && props.checklist.dirty_entries !== undefined) ||
								(check.kind === "commits" && props.checklist.outside_commits !== undefined) ||
								(check.kind === "sessions" && props.checklist.sessions !== undefined));
						const status = () => (
							<svg
								class={s.status}
								viewBox="0 0 16 16"
								role="img"
								aria-label={check.passed ? "Pass" : "Blocks Delete"}
								fill="currentColor"
							>
								<path
									fill-rule="evenodd"
									d={
										check.passed
											? "M6 12 2 8l1.5-1.5L6 9l6.5-6.5L14 4z"
											: "M8 1 15.5 14.5h-15zM7.25 6h1.5v4.5h-1.5zM7.25 11.5h1.5V13h-1.5z"
									}
								/>
							</svg>
						);
						return (
							<li data-passed={check.passed}>
								<Show
									when={expandable()}
									fallback={
										<div class={s.plain}>
											{status()}
											<span>{check.label}</span>
										</div>
									}
								>
									<div class={s.groupHeader}>
										<button
											type="button"
											data-control-layout="row"
											class={s.disclosure}
											aria-expanded={open()}
											onClick={() => setOpen(!open())}
										>
											<Chevron />
											{status()}
											<span>{check.label}</span>
										</button>
										<Show when={check.kind !== "sessions"}>
											<Button
												variant="ghost"
												size="compact"
												onClick={() => openGit(check.kind === "commits" ? "log" : "changes")}
											>
												Open in Git panel
											</Button>
										</Show>
									</div>
									<Show when={open()}>
										<div class={s.list}>
											<Show when={check.kind === "files"}>
												<For each={props.checklist.dirty_entries}>
													{(file) => <FileReview file={file} path={props.checklist.checkout_path!} scope="head" />}
												</For>
												<Show when={props.checklist.files_more}>
													<p class={s.notice}>{props.checklist.files_more}</p>
												</Show>
											</Show>
											<Show when={check.kind === "commits"}>
												<For each={props.checklist.outside_commits}>
													{(commit) => <CommitReview commit={commit} path={props.checklist.checkout_path!} />}
												</For>
												<Show when={props.checklist.commits_more}>
													<p class={s.notice}>{props.checklist.commits_more}</p>
												</Show>
											</Show>
											<Show when={check.kind === "sessions"}>
												<For each={props.checklist.sessions}>
													{(session) => (
														<div class={s.session}>
															<span class={s.path}>
																{terminalsStore.get(terminalsStore.getTerminalForSession(session.session_id) ?? "")
																	?.name || (session.name !== session.session_id ? session.name : "Terminal or agent")}
															</span>
															<Show when={terminalsStore.getTerminalForSession(session.session_id)}>
																{(terminal) => (
																	<Button
																		variant="ghost"
																		size="compact"
																		onClick={() => {
																			const id = terminal();
																			props.onClose();
																			terminalsStore.setActive(id);
																		}}
																	>
																		Go to tab
																	</Button>
																)}
															</Show>
														</div>
													)}
												</For>
											</Show>
										</div>
									</Show>
								</Show>
							</li>
						);
					}}
				</For>
			</ul>
			<div class={s.explanation}>
				<div>
					<strong>Archive</strong>
					<span>{props.checklist.archive_explanation}</span>
				</div>
				<div>
					<strong>Delete</strong>
					<span>
						{!props.checklist.can_delete && "Unavailable — "}
						{props.checklist.delete_explanation}
					</span>
				</div>
				<Show when={props.checklist.can_remove_keeping_branch}>
					<div>
						<strong>Remove, keep branch</strong>
						<span>{props.checklist.remove_explanation}</span>
					</div>
				</Show>
			</div>
		</>
	);
};
