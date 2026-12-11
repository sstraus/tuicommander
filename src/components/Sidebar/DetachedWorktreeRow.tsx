import { type Component, createSignal, Show } from "solid-js";
import { type DetachedWorktree, useRepository } from "../../hooks/useRepository";
import { t } from "../../i18n";
import { repositoriesStore } from "../../stores/repositories";
import { PromptDialog } from "../PromptDialog";
import { Button } from "../ui/Button";
import s from "./Sidebar.module.css";

type BranchPrompt = "reattach" | "save-and-remove";

/** A linked checkout with no branch: reattach it to a new branch, or remove it.
 *  Removal never drops the only copy of a commit without an explicit choice. */
export const DetachedWorktreeRow: Component<{ repoPath: string; checkout: DetachedWorktree }> = (props) => {
	const repo = useRepository();
	const [busy, setBusy] = createSignal(false);
	const [confirmRemove, setConfirmRemove] = createSignal(false);
	const [unreferenced, setUnreferenced] = createSignal(false);
	const [prompt, setPrompt] = createSignal<BranchPrompt | null>(null);
	const [error, setError] = createSignal<string | null>(null);

	async function run(
		action: "reattach" | "remove",
		options: { branch?: string; allowUnreferencedHead?: boolean } = {},
	) {
		setBusy(true);
		setError(null);
		try {
			const result = await repo.resolveDetachedWorktree(props.repoPath, props.checkout.path, action, options);
			if (result.outcome === "head_not_on_any_ref") {
				setUnreferenced(true);
				return;
			}
			setUnreferenced(false);
			repositoriesStore.bumpGitRevision(props.repoPath);
		} catch (e) {
			setError(String(e).replace(/^Error:\s*/, ""));
		} finally {
			setBusy(false);
			setConfirmRemove(false);
		}
	}

	return (
		<div data-testid="detached-worktree">
			<div class={s.detachedWorktree} data-tooltip={`${props.checkout.path}\n${props.checkout.head}`}>
				<span class={s.detachedName}>{props.checkout.directory_name}</span>
				<span class={s.detachedState}>
					{props.checkout.short_head} {t("sidebar.detached", "detached")}
				</span>
				<span class={s.detachedActions}>
					<Button
						size="compact"
						variant="ghost"
						disabled={busy()}
						data-testid="detached-worktree-reattach"
						data-tooltip={t("sidebar.detachedReattachHint", "Create a branch at this commit and check it out here")}
						onClick={() => setPrompt("reattach")}
					>
						{t("sidebar.detachedReattach", "Branch")}
					</Button>
					<Button
						size="compact"
						variant={confirmRemove() ? "danger" : "ghost"}
						disabled={busy()}
						data-testid="detached-worktree-remove"
						aria-label={t("sidebar.detachedRemove", "Remove checkout")}
						data-tooltip={t("sidebar.detachedRemoveHint", "Remove this checkout folder (git worktree remove)")}
						onClick={() => (confirmRemove() ? run("remove") : setConfirmRemove(true))}
						onBlur={() => setConfirmRemove(false)}
					>
						{confirmRemove() ? t("sidebar.diagnosticPruneConfirm", "Confirm?") : "×"}
					</Button>
				</span>
			</div>
			<Show when={unreferenced()}>
				<div class={s.detachedWarning} data-testid="detached-worktree-unreferenced">
					<span class={s.detachedWarningText}>
						{t("sidebar.detachedUnreferenced", "Commit {head} is on no branch", {
							head: props.checkout.short_head,
						})}
					</span>
					<Button
						size="compact"
						variant="ghost"
						disabled={busy()}
						data-testid="detached-worktree-save-remove"
						onClick={() => setPrompt("save-and-remove")}
					>
						{t("sidebar.detachedSaveRemove", "Branch & remove")}
					</Button>
					<Button
						size="compact"
						variant="danger"
						disabled={busy()}
						data-testid="detached-worktree-force-remove"
						onClick={() => run("remove", { allowUnreferencedHead: true })}
					>
						{t("sidebar.detachedForceRemove", "Remove anyway")}
					</Button>
				</div>
			</Show>
			<Show when={error()}>
				<div class={s.diagnosticError} data-testid="detached-worktree-error" data-tooltip={error()}>
					{error()}
				</div>
			</Show>
			<PromptDialog
				visible={prompt() !== null}
				title={
					prompt() === "reattach"
						? t("sidebar.detachedReattachTitle", "Create branch here")
						: t("sidebar.detachedSaveRemoveTitle", "Save commit in a branch, then remove")
				}
				subtitle={`${props.checkout.directory_name} · ${props.checkout.short_head}`}
				placeholder={t("sidebar.detachedBranchPlaceholder", "Branch name")}
				confirmLabel={
					prompt() === "reattach"
						? t("sidebar.detachedReattachConfirm", "Create")
						: t("sidebar.detachedSaveRemoveConfirm", "Save & remove")
				}
				defaultValue={props.checkout.directory_name}
				onClose={() => setPrompt(null)}
				onConfirm={(name) => {
					const mode = prompt();
					setPrompt(null);
					const branch = name.trim();
					if (!branch) return;
					void run(mode === "reattach" ? "reattach" : "remove", { branch });
				}}
			/>
		</div>
	);
};
