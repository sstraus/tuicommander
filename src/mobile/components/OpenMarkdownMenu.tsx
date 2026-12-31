import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { Button } from "../../components/ui/Button";
import { CloseIcon } from "../../components/ui/CloseIcon";
import { HttpRpcError, rpc, subscribeEvents } from "../../transport";
import styles from "../screens/SessionDetailScreen.module.css";

export interface OpenMarkdownTab {
	id: string;
	title: string;
	relative_path: string;
	folder?: string | null;
	absolute_path: string;
	fs_root: string;
	opener_tuic_session?: string;
}

export function createOpenMarkdownTabs(getCwd: () => string | null) {
	const cwd = createMemo(getCwd);
	const [connected, setConnected] = createSignal(false);
	const [tabState, setTabs] = createStore<OpenMarkdownTab[]>([]);
	const tabs = () => tabState;
	const [error, setError] = createSignal("");
	const [loading, setLoading] = createSignal(true);
	let request = 0;
	let disposed = false;
	async function refresh(path = cwd()) {
		const current = ++request;
		if (!path) {
			setLoading(false);
			setError("Repository path is unavailable.");
			return;
		}
		try {
			const result = await rpc<OpenMarkdownTab[]>("list_open_markdown_tabs", { cwd: path });
			if (disposed || current !== request) return;
			if (!Array.isArray(result)) throw new Error("Invalid Markdown tab list");
			setTabs(reconcile(result, { key: "id" }));
			setError("");
		} catch {
			if (disposed || current !== request) return;
			setTabs([]);
			setError("Could not load open Markdown tabs.");
		} finally {
			if (!disposed && current === request) setLoading(false);
		}
	}
	createEffect(() => {
		const path = cwd();
		if (connected()) {
			void refresh(path);
		}
	});
	onMount(() => {
		// Start listening before reading; onResync rereads when SSE first becomes live.
		const subscription = subscribeEvents(
			{ "open-markdown-tabs-changed": () => void refresh(), "repositories-changed": () => void refresh() },
			{ onResync: () => void refresh() },
		);
		subscription
			.then(() => {
				if (!disposed) setConnected(true);
			})
			.catch(() => {
				if (!disposed) {
					setLoading(false);
					setError("Could not follow open Markdown tabs.");
				}
			});
		onCleanup(() => {
			disposed = true;
			subscription.then((unsubscribe) => unsubscribe()).catch(() => {});
		});
	});
	return { tabs, error, loading };
}

export function OpenMarkdownMenu(props: {
	cwd: string | null;
	source?: ReturnType<typeof createOpenMarkdownTabs>;
	onOpen: (tab: OpenMarkdownTab) => void;
}) {
	const { tabs, error, loading } = props.source ?? createOpenMarkdownTabs(() => props.cwd);

	const [closeError, setCloseError] = createSignal<{ id: string; message: string } | null>(null);
	const [closing, setClosing] = createSignal<ReadonlySet<string>>(new Set());
	async function close(tab: OpenMarkdownTab) {
		if (!props.cwd || closing().has(tab.id)) return;
		setCloseError(null);
		setClosing((ids) => new Set([...ids, tab.id]));
		try {
			await rpc("close_open_markdown_tab", { cwd: props.cwd, id: tab.id });
		} catch (error) {
			setCloseError({
				id: tab.id,
				message: error instanceof HttpRpcError ? error.detail : String(error instanceof Error ? error.message : error),
			});
		} finally {
			setClosing((ids) => new Set([...ids].filter((id) => id !== tab.id)));
		}
	}

	return (
		<section role="region" aria-label="Markdown" class={styles.markdownSection}>
			<div class={styles.markdownHeading}>Markdown</div>
			<Show when={!loading()} fallback={<div class={styles.markdownStatus}>Loading…</div>}>
				<Show
					when={!error()}
					fallback={
						<div class={styles.markdownStatus} role="alert">
							{error()}
						</div>
					}
				>
					<For each={tabs()} fallback={<div class={styles.markdownStatus}>No open Markdown tabs</div>}>
						{(tab) => (
							<div>
								<div class={styles.markdownRow}>
									<button
										data-control-layout="row"
										type="button"
										class={styles.markdownEntry}
										title={tab.relative_path}
										aria-label={`${tab.title} ${tab.relative_path}`}
										onClick={() => props.onOpen(tab)}
									>
										<span>{tab.title}</span>
										<Show when={tab.folder}>
											<span class={styles.markdownPath}>{tab.folder}</span>
										</Show>
									</button>
									<Button
										shape="icon"
										variant="ghost"
										aria-label={`Close ${tab.title}`}
										disabled={closing().has(tab.id)}
										onClick={() => void close(tab)}
									>
										<CloseIcon size={16} />
									</Button>
								</div>
								<Show when={closeError()?.id === tab.id && closeError()}>
									{(failure) => (
										<div
											class={styles.markdownStatus}
											role="alert"
											ref={(el) => queueMicrotask(() => el.scrollIntoView({ block: "nearest" }))}
										>
											{failure().message}
										</div>
									)}
								</Show>
							</div>
						)}
					</For>
				</Show>
			</Show>
		</section>
	);
}
