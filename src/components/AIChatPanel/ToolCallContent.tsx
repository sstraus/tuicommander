import { type Component, createMemo, For, Match, Show, Switch } from "solid-js";
import type { AcpDiff, AcpDiffChange, AcpDiffChanges, AcpTerminal, AcpToolCallContent } from "../../types/acp";
import { stripAnsi } from "../../utils/stripAnsi";
import { DiffViewer, parseDiffFiles } from "../ui/DiffViewer";
import s from "./AIChatPanel.module.css";

/**
 * The structured content of one tool call: an edit diff or a live terminal.
 * Plain text content stays in the tool-call body of the transcript.
 */

const OPERATION_LABEL: Record<string, string> = {
	add: "Added",
	delete: "Deleted",
	modify: "Modified",
	move: "Moved",
	copy: "Copied",
};

/** The paths an ACP v2 diff names, for the one-line summary and for search. */
export function diffChangePaths(diff: AcpDiffChanges): string[] {
	return diff.changes.map((change) => change.path);
}

function isDiffChanges(content: AcpToolCallContent): content is { type: "diff" } & AcpDiffChanges {
	return content.type === "diff" && Array.isArray((content as Partial<AcpDiffChanges>).changes);
}

/** ACP v1: one file with its old and new text. */
const TextDiff: Component<{ diff: AcpDiff }> = (props) => (
	<figure class={s.editDiff} aria-label={`Edit diff: ${props.diff.path}`}>
		<figcaption>{props.diff.path}</figcaption>
		<div class={s.editDiffScroll} role="region" aria-label={`Scrollable edit: ${props.diff.path}`} tabindex="0">
			<div class={s.editDiffVersions}>
				<Show when={props.diff.oldText != null}>
					<div class={s.editDiffOld}>
						<span>Old</span>
						<pre aria-label="Old text">{props.diff.oldText}</pre>
					</div>
				</Show>
				<div class={s.editDiffNew}>
					<span>New</span>
					<pre aria-label="New text">{props.diff.newText}</pre>
				</div>
			</div>
		</div>
	</figure>
);

const changeLabel = (change: AcpDiffChange) => OPERATION_LABEL[change.operation] ?? change.operation;

/** ACP v2: the changed files, and the patch text when the agent sent one. */
const ChangesDiff: Component<{ diff: AcpDiffChanges }> = (props) => {
	// One viewer per file: the viewer renders one file's hunks.
	const patches = createMemo(() =>
		parseDiffFiles(props.diff.patch?.text ?? "").map((file) => ({
			path: file.path,
			text: file.lines.map((line) => line.content).join("\n"),
		})),
	);
	return (
		<figure class={s.editDiff} aria-label="Changed files">
			<ul class={s.diffChanges}>
				<For each={props.diff.changes}>
					{(change) => (
						<li>
							<span class={s.diffChangeOperation} data-operation={change.operation}>
								{changeLabel(change)}
							</span>
							<span class={s.diffChangePath}>
								{change.oldPath ? `${change.oldPath} → ${change.path}` : change.path}
							</span>
						</li>
					)}
				</For>
			</ul>
			<For each={patches()}>
				{(patch) => (
					<div class={s.editDiffScroll} role="region" aria-label={`Patch: ${patch.path}`} tabindex="0">
						<DiffViewer diff={patch.text} mode="unified" />
					</div>
				)}
			</For>
		</figure>
	);
};

function exitLabel(terminal: AcpTerminal): string {
	const exit = terminal.exitStatus;
	if (!exit) return "Running";
	if (exit.exitCode != null) return `Exited ${exit.exitCode}`;
	return exit.signal ? `Signal ${exit.signal}` : "Exited";
}

/** An agent-owned terminal: its command and the output it produced so far. */
const TerminalOutput: Component<{ terminal: AcpTerminal }> = (props) => (
	<figure class={s.toolTerminal} aria-label={`Terminal: ${props.terminal.command ?? ""}`}>
		<figcaption>
			<code>{props.terminal.command}</code>
			<span class={s.toolTerminalState}>{exitLabel(props.terminal)}</span>
		</figcaption>
		<Show when={props.terminal.truncated}>
			<div class={s.toolTerminalNote}>Earlier output is not shown.</div>
		</Show>
		<Show when={props.terminal.output}>
			<div class={s.toolTerminalScroll} role="region" aria-label="Terminal output" tabindex="0">
				<pre>{stripAnsi(props.terminal.output)}</pre>
			</div>
		</Show>
	</figure>
);

export const ToolCallContent: Component<{
	content: AcpToolCallContent;
	/** The terminal a `terminal` content names, when its updates arrived. */
	terminal?: (terminalId: string) => AcpTerminal | undefined;
}> = (props) => (
	<Switch>
		<Match when={isDiffChanges(props.content) && props.content}>{(diff) => <ChangesDiff diff={diff()} />}</Match>
		<Match when={props.content.type === "diff" && (props.content as AcpDiff)}>
			{(diff) => <TextDiff diff={diff()} />}
		</Match>
		<Match when={props.content.type === "terminal" && props.content}>
			{(content) => (
				<Show
					when={props.terminal?.(content().terminalId)}
					fallback={<div class={s.toolCallBody}>terminal {content().terminalId}</div>}
				>
					{(terminal) => <TerminalOutput terminal={terminal()} />}
				</Show>
			)}
		</Match>
	</Switch>
);
