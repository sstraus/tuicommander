import { type JSX, Show, untrack } from "solid-js";
import { pathBasename } from "../../utils/pathUtils";
import { Button } from "../ui/Button";
import { ComposePinIcon, RepositoryPinIcon } from "./ComposeActionIcons";
import s from "./ComposeControl.module.css";
import type { ComposePort } from "./composeControlLogic";
import type { ComposerHost } from "./composerHost";

/**
 * A command of the context box. Its button stays the same node when the port publishes the command
 * again: a tap on a replaced button is lost. `keep` holds the offer of this opening, so that no row
 * moves in the phone menu; a command that goes away is then disabled.
 */
function ContextAction(props: { port: ComposePort; name: "compact" | "reset"; keep?: boolean }) {
	const command = () => props.port.context?.[props.name]();
	const offered = untrack(() => !!command());
	return (
		<Show when={props.keep ? offered : !!command()}>
			<Button
				type="button"
				variant="ghost"
				disabled={!command() || !!command()?.unavailable}
				title={command()?.unavailable}
				onClick={() => {
					const current = command();
					props.port.context?.setOpen(false);
					void current?.run?.();
				}}
			>
				{props.name === "compact" ? "Compact context" : "Fresh start"}
			</Button>
		</Show>
	);
}

/**
 * One presentation of destination information, inline or in the phone menu.
 * A card shows it in two lines: `repository` above the field, `meta` below it.
 * `children` are the commands that a narrow card moves off the field's row.
 */
export function PortableComposeInformation(props: {
	host: Pick<ComposerHost, "t" | "repositoryColor">;
	port: ComposePort;
	embedded?: boolean;
	part?: "repository" | "meta";
	children?: JSX.Element;
}) {
	const { t, repositoryColor: getRepoTextColor } = props.host;
	return (
		<Show when={props.port.repository?.path() || props.port.context?.available() || props.port.settings}>
			<div
				class={`${s.actions} ${s.hostActions}`}
				data-compose-information
				data-embedded={props.embedded || undefined}
				data-part={props.part}
			>
				<Show when={props.part !== "meta" && props.port.repository?.path()}>
					{(path) => (
						<div class={s.actions}>
							<Show
								when={props.part === "repository"}
								fallback={
									<span title={path()} style={{ color: getRepoTextColor(path()) }}>
										{pathBasename(path())}
									</span>
								}
							>
								<span class={s.repository}>
									{t("aiChat.repository", "Repository")} ·{" "}
									<strong title={path()} style={{ color: getRepoTextColor(path()) }}>
										{pathBasename(path())}
									</strong>
								</span>
							</Show>
							<Button
								type="button"
								variant="ghost"
								shape="icon"
								aria-pressed={props.port.repository?.pinned()}
								aria-label={props.port.repository?.pinned() ? "Unpin repository" : "Pin repository"}
								disabled={!props.port.repository?.enabled()}
								onClick={() => props.port.repository?.toggle()}
							>
								{props.part === "repository" ? <RepositoryPinIcon /> : <ComposePinIcon />}
							</Button>
						</div>
					)}
				</Show>
				<Show when={props.part !== "repository" && props.port.context?.available()}>
					<details
						class={s.context}
						open={props.port.context?.open()}
						onToggle={(event) => props.port.context?.setOpen(event.currentTarget.open)}
						onFocusOut={(event) => {
							if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget as Node))
								props.port.context?.setOpen(false);
						}}
						onKeyDown={(event) => {
							if (event.key === "Escape") {
								event.preventDefault();
								event.stopPropagation();
								props.port.context?.setOpen(false);
							}
						}}
					>
						<summary data-control-layout="disclosure" aria-label="Context menu">
							<Show when={props.port.context?.usage()} fallback="Context">
								{(usage) => (
									<span aria-label="Context usage">
										{Math.round((Math.max(0, usage().size - usage().used) / usage().size) * 100)}% free
									</span>
								)}
							</Show>
						</summary>
						<section class={s.contextPopup} aria-label="Context details">
							<strong>Context</strong>
							<Show
								when={props.port.context?.usage()}
								fallback={
									<>
										<span>No context usage reported yet.</span>
										<span>Cost: unknown</span>
									</>
								}
							>
								{(usage) => (
									<>
										<strong>{Math.round((usage().used / usage().size) * 100)}% used</strong>
										<span>
											{usage().used.toLocaleString()} of {usage().size.toLocaleString()} tokens
										</span>
										<progress aria-label="Context occupancy" max={usage().size} value={usage().used} />
										<span>{Math.max(0, usage().size - usage().used).toLocaleString()} tokens nominally remaining</span>
										<Show when={usage().cost} fallback={<span>Cost: unknown</span>}>
											{(cost) => (
												<span>
													{cost().currency} {cost().amount}
												</span>
											)}
										</Show>
									</>
								)}
							</Show>
							<div class={s.actions}>
								<ContextAction port={props.port} name="compact" keep={props.embedded} />
								<ContextAction port={props.port} name="reset" keep={props.embedded} />
							</div>
						</section>
					</details>
				</Show>
				{props.children}
				<Show when={props.part !== "repository" && props.port.settings}>
					{(settings) => (
						<Show when={settings().open} fallback={<span class={s.hint}>{settings().summary()}</span>}>
							<Button
								type="button"
								variant="ghost"
								aria-label={settings().label ?? "Change model, reasoning and mode"}
								disabled={!settings().enabled()}
								title={
									settings().enabled()
										? (settings().label ?? "Change model, reasoning and mode")
										: settings().unavailable()
								}
								onClick={() => settings().open?.()}
							>
								<span class={s.settingsSummary} title={settings().summary()}>
									{settings().summary()}
								</span>
							</Button>
						</Show>
					)}
				</Show>
			</div>
		</Show>
	);
}
