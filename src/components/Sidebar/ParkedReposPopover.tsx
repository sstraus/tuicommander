import { type Component, For, onCleanup, onMount, Show } from "solid-js";
import type { RepositoryState } from "../../stores/repositories";
import { repositoriesStore } from "../../stores/repositories";
import { Button } from "../ui/Button";
import s from "./Sidebar.module.css";

export interface ParkedReposPopoverProps {
	onClose: () => void;
	onUnpark: (repoPath: string) => void;
	/** Removes the repository from TUIC after confirmation; nothing on disk is deleted. */
	onRemove: (repoPath: string) => void;
}

export const ParkedReposPopover: Component<ParkedReposPopoverProps> = (props) => {
	let popoverRef: HTMLDivElement | undefined;

	const parkedRepos = () => repositoriesStore.getParkedRepos();

	// Close on click outside or Escape
	onMount(() => {
		let attached = false;
		const handleClick = (e: MouseEvent) => {
			if (popoverRef && !popoverRef.contains(e.target as Node)) {
				props.onClose();
			}
		};
		const handleKey = (e: KeyboardEvent) => {
			if (e.key === "Escape") props.onClose();
		};
		// Delay listener to avoid closing from the click that opened us
		const rafId = requestAnimationFrame(() => {
			attached = true;
			document.addEventListener("mousedown", handleClick);
			document.addEventListener("keydown", handleKey);
		});
		onCleanup(() => {
			cancelAnimationFrame(rafId);
			if (attached) {
				document.removeEventListener("mousedown", handleClick);
				document.removeEventListener("keydown", handleKey);
			}
		});
	});

	return (
		<div ref={popoverRef} class={s.parkedPopover}>
			<div class={s.parkedPopoverHeader}>Parked Repositories</div>
			<Show when={parkedRepos().length === 0}>
				<div class={s.parkedPopoverEmpty}>No parked repositories</div>
			</Show>
			<For each={parkedRepos()}>
				{(repo: RepositoryState) => (
					<div class={s.parkedPopoverItem}>
						<Button
							size="compact"
							variant="ghost"
							class={s.parkedPopoverName}
							onClick={() => props.onUnpark(repo.path)}
							data-tooltip={`Unpark and switch to ${repo.displayName}`}
							data-tooltip-pos="bottom"
						>
							{repo.displayName}
						</Button>
						<Button
							size="compact"
							variant="ghost"
							class={s.parkedPopoverUnpark}
							onClick={() => {
								repositoriesStore.setPark(repo.path, false);
							}}
							aria-label="Unpark"
							data-tooltip="Unpark"
							data-tooltip-pos="bottom"
							data-tooltip-align="right"
						>
							<svg width="12" height="12" viewBox="0 0 16 16" fill="none">
								<path
									d="M8 14V5M4 8l4-4 4 4"
									stroke="currentColor"
									stroke-width="1.4"
									stroke-linecap="round"
									stroke-linejoin="round"
								/>
							</svg>
						</Button>
						<Button
							size="compact"
							variant="ghost"
							class={`${s.parkedPopoverUnpark} ${s.parkedPopoverRemove}`}
							onClick={() => props.onRemove(repo.path)}
							aria-label={`Remove ${repo.displayName}`}
							data-tooltip="Remove repository"
							data-tooltip-pos="bottom"
							data-tooltip-align="right"
						>
							<svg width="12" height="12" viewBox="0 0 16 16" fill="none">
								<path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
							</svg>
						</Button>
					</div>
				)}
			</For>
		</div>
	);
};
