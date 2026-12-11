import { type Component, createResource, createSignal, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { isTauri } from "../../transport";
import { saveDialog } from "../../utils/nativeDialog";
import { pathBasename } from "../../utils/pathUtils";
import { FileIcon } from "../FileBrowserPanel/FileIcon";
import { formatSize } from "../FileBrowserPanel/fileUtils";
import { Button } from "../ui/Button";
import s from "./ChatResultFile.module.css";
import { chatResultFileLocation, downloadChatResultFile, MAX_BROWSER_RESULT_BYTES } from "./chatResultFiles";

type Stat = { exists: boolean; is_dir: boolean; size: number };

export const ChatResultFile: Component<{
	path: string;
	connectionId?: string;
	workspaceRoot?: string;
	onOpen?: (path: string) => void | Promise<boolean | undefined> | Promise<void>;
}> = (props) => {
	const name = () => pathBasename(props.path);
	const location = () => chatResultFileLocation(props.path, props.connectionId, props.workspaceRoot);
	const nativeSave = () => isTauri() && !props.connectionId;
	async function stat(): Promise<Stat | null> {
		if (!location()) return null;
		try {
			const info = await invoke<Stat>("stat_path", { path: props.path }, props.connectionId ?? null);
			return info.exists && !info.is_dir ? info : null;
		} catch {
			return null;
		}
	}
	const [info, { refetch }] = createResource(() => ({ path: props.path, owner: location() }), stat);
	const [pending, setPending] = createSignal(false);
	const [failed, setFailed] = createSignal(false);
	async function act(save: boolean) {
		if (pending()) return;
		setPending(true);
		setFailed(false);
		try {
			const current = await stat();
			const owner = location();
			if (!current || !owner) {
				await refetch();
				return;
			}
			if (!save) {
				if ((await props.onOpen?.(props.path)) === false) setFailed(true);
			} else if (nativeSave()) {
				const destination = await saveDialog({ fileName: name() });
				if (destination) await invoke("copy_path_abs", { from: props.path, to: destination }, null);
			} else await downloadChatResultFile(owner, props.connectionId, name(), current.size);
		} catch {
			setFailed(true);
			void refetch();
		} finally {
			setPending(false);
		}
	}
	return (
		<div class={s.card}>
			<FileIcon name={name()} isDir={false} />
			<div class={s.details}>
				<strong>{name()}</strong>
				<Show
					when={info.latest}
					fallback={
						<span>
							{info.loading
								? t("chatFile.checking", "Checking file…")
								: t("chatFile.unavailable", "No longer available")}
						</span>
					}
				>
					{(current) => <span>{formatSize(current().size) || "0 B"}</span>}
				</Show>
			</div>
			<Show when={info.latest}>
				{(current) => (
					<div class={s.actions}>
						<Show when={props.onOpen}>
							<Button variant="ghost" size="compact" disabled={pending()} onClick={() => void act(false)}>
								{t("chatFile.open", "Open")}
							</Button>
						</Show>
						<Show
							when={nativeSave() || current().size <= MAX_BROWSER_RESULT_BYTES}
							fallback={<span>{t("chatFile.tooLarge", "Too large for browser download")}</span>}
						>
							<Button size="compact" disabled={pending()} onClick={() => void act(true)}>
								{t("chatFile.save", "Save as…")}
							</Button>
						</Show>
					</div>
				)}
			</Show>
			<Show when={failed()}>
				<span role="alert">{t("chatFile.failed", "Could not open or save this file.")}</span>
			</Show>
		</div>
	);
};
