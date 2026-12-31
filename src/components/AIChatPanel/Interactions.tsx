import { Button } from "../ui/Button";
import { ContentRenderer } from "../ui/ContentRenderer";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { Switch as CheckboxSwitch } from "../ui/Switch";
/**
 * The two questions an agent can block on, and the only answers it will take.
 *
 * A permission request is answered with one of the option ids the agent
 * published — never with an Allow/Deny pair invented here, which would answer a
 * question nobody asked. An elicitation is drawn only in `form` mode: the Rust
 * client answers `cancel` to every other mode before it reaches a host, so a
 * form drawn for anything else would be a form for a mode this client never
 * advertised.
 */

import { type Component, createEffect, createSignal, For, type JSX, Match, Show, Switch } from "solid-js";
import type { AcpAnsweredRequest } from "../../stores/acp";
import type {
	AcpCreateElicitationRequest,
	AcpHostRequestId,
	AcpMcpCall,
	AcpPendingInteraction,
	AcpRequestPermissionRequest,
} from "../../types/acp";
import { cx } from "../../utils";
import s from "./AIChatPanel.module.css";
import { ToolTitle } from "./ToolTitle";

/** One field of an elicitation form, as far as a panel can draw it. */
export interface ElicitationField {
	name: string;
	label: string;
	type: "string" | "number" | "boolean" | "enum";
	choices: string[];
	required: boolean;
}

/**
 * Read the fields out of a requested schema.
 *
 * Deliberately shallow: a nested object or an array has no single control to
 * draw, and guessing one would collect a value the agent cannot read back. An
 * unreadable schema yields no fields, which renders as a message with accept
 * and decline — the agent still gets an answer.
 */
export function elicitationFields(schema: unknown): ElicitationField[] {
	if (!schema || typeof schema !== "object") return [];
	const properties = (schema as { properties?: unknown }).properties;
	if (!properties || typeof properties !== "object") return [];
	const required = new Set(
		Array.isArray((schema as { required?: unknown }).required)
			? ((schema as { required: unknown[] }).required.filter((name) => typeof name === "string") as string[])
			: [],
	);
	return Object.entries(properties as Record<string, unknown>).flatMap(([name, raw]) => {
		if (!raw || typeof raw !== "object") return [];
		const property = raw as { type?: unknown; title?: unknown; description?: unknown; enum?: unknown };
		const choices = Array.isArray(property.enum) ? property.enum.map(String) : [];
		const declared = typeof property.type === "string" ? property.type : "string";
		if (
			choices.length === 0 &&
			declared !== "string" &&
			declared !== "number" &&
			declared !== "integer" &&
			declared !== "boolean"
		) {
			return [];
		}
		const type: ElicitationField["type"] =
			choices.length > 0 ? "enum" : declared === "boolean" ? "boolean" : declared === "string" ? "string" : "number";
		return [
			{
				name,
				label: typeof property.title === "string" ? property.title : name,
				type,
				choices,
				required: required.has(name),
			},
		];
	});
}

/**
 * The prompt's own words.
 *
 * Always drawn as text. The title is plain text by the standard, and the
 * agent's Markdown belongs to `description` alone.
 */
function permissionTitle(request: AcpRequestPermissionRequest): string {
	if (typeof request.title === "string" && request.title) return request.title;
	return "The agent is asking for permission.";
}

type PermissionSubject = { type: "tool_call"; title: string } | { type: "command"; command: string; cwd: string };

/**
 * What the permission is for, when it is one of the two subjects ACP v2 names.
 *
 * A subject type this client does not know yields nothing, which leaves the
 * generic prompt: the title, the description and the agent's own options.
 */
function permissionSubject(request: AcpRequestPermissionRequest): PermissionSubject | null {
	const subject = request.subject;
	if (!subject || typeof subject !== "object") return null;
	const { type, command, cwd, toolCall } = subject as Record<string, unknown>;
	if (type === "command" && typeof command === "string" && typeof cwd === "string") {
		return { type, command, cwd };
	}
	if (type === "tool_call" && toolCall && typeof toolCall === "object") {
		const title = (toolCall as { title?: unknown }).title;
		// ego repeats the prompt title on the tool call; saying it twice adds nothing.
		if (typeof title === "string" && title && title !== request.title) return { type, title };
	}
	return null;
}

/** The MCP call that the backend read from the request, whichever program sent it. */
const mcpCall = (request: AcpRequestPermissionRequest) =>
	request._meta?.["it.straus.tuicommander/mcpCall"] as AcpMcpCall | undefined;

/** Whether the title or the description already holds `name` as a whole word. */
function saysName(request: AcpRequestPermissionRequest, name: string): boolean {
	const text = ` ${request.title} ${request.description ?? ""} `;
	return text.split(name).some((before, index, parts) => {
		const after = parts[index + 1];
		return after !== undefined && !/[\w-]$/.test(before) && !/^[\w-]/.test(after);
	});
}

/**
 * The names of the call that the card text leaves out. A server called like its
 * tool is always shown: the text may mean the tool.
 */
function unsaidNames(request: AcpRequestPermissionRequest): { tool?: string; server?: string } | null {
	const call = mcpCall(request);
	if (!call) return null;
	const tool = saysName(request, call.tool) ? undefined : call.tool;
	const server = call.server && call.server !== call.tool && saysName(request, call.server) ? undefined : call.server;
	return tool || server ? { tool, server } : null;
}

/**
 * The arguments of an MCP tool call, one `name: value` line each.
 *
 * A text with a line break stays JSON, so it cannot look like another argument.
 */
function permissionArguments(request: AcpRequestPermissionRequest): string[] {
	return Object.entries(mcpCall(request)?.arguments ?? {}).map(([name, value]) =>
		typeof value === "string" && !/[\r\n]/.test(value) ? `${name}: ${value}` : `${name}: ${spacedJson(value)}`,
	);
}

/** JSON on one line with a space after each comma and colon, so a long value can wrap. */
const spacedJson = (value: unknown) =>
	JSON.stringify(value, null, 1)
		.replace(/,\n\s*/g, ", ")
		.replace(/\n\s*/g, "");

const PermissionCard: Component<{
	requestId: AcpHostRequestId;
	request: AcpRequestPermissionRequest;
	onAnswer: (requestId: AcpHostRequestId, optionId: string) => void;
	onDismiss: (requestId: AcpHostRequestId) => void;
}> = (props) => (
	<div class={s.approvalCard}>
		<div class={s.approvalText}>{permissionTitle(props.request)}</div>
		<Show when={props.request.description}>
			{(description) => (
				<div class={s.approvalDescription} data-markdown-density="compact">
					<ContentRenderer content={description()} untrustedContent />
				</div>
			)}
		</Show>
		<Show when={permissionSubject(props.request)}>
			{(subject) => (
				<div class={s.approvalSubject} data-permission-subject={subject().type}>
					{((value: PermissionSubject) =>
						value.type === "command" ? (
							<>
								<code>{value.command}</code>
								<span class={s.approvalSubjectCwd}>{value.cwd}</span>
							</>
						) : (
							<ToolTitle title={value.title} />
						))(subject())}
				</div>
			)}
		</Show>
		<Show when={unsaidNames(props.request)}>
			{(names) => (
				<div class={s.approvalSubject}>
					<Show when={names().tool}>{(tool) => <code>{tool()}</code>}</Show>
					<Show when={names().server}>
						{(server) => <span class={s.approvalSubjectCwd}>MCP server: {server()}</span>}
					</Show>
				</div>
			)}
		</Show>
		<Show when={permissionArguments(props.request).length > 0}>
			<div class={s.approvalArguments}>
				<For each={permissionArguments(props.request)}>{(line) => <div>{line}</div>}</For>
			</div>
		</Show>
		<div class={s.approvalActions}>
			{/* The agent's own options, in the agent's own order. */}
			<For each={props.request.options}>
				{(option) => (
					<Button
						type="button"
						class={cx(option.kind === "allow_always" && s.alwaysAllowBtn)}
						onClick={() => props.onAnswer(props.requestId, option.optionId)}
					>
						<span class={s.approvalOptionLabel} title={option.name}>
							{option.name}
						</span>
					</Button>
				)}
			</For>
			<Button type="button" onClick={() => props.onDismiss(props.requestId)}>
				Dismiss
			</Button>
		</div>
	</div>
);

const ElicitationCard: Component<{
	requestId: AcpHostRequestId;
	request: AcpCreateElicitationRequest;
	onAccept: (requestId: AcpHostRequestId, content: Record<string, unknown>) => void;
	onDecline: (requestId: AcpHostRequestId) => void;
	onCancel: (requestId: AcpHostRequestId) => void;
}> = (props) => {
	const [values, setValues] = createSignal<Record<string, unknown>>({});
	const fields = () => elicitationFields(props.request.requestedSchema);
	const quickChoice = () => {
		const schema = props.request.requestedSchema;
		const properties = schema && typeof schema === "object" ? (schema as { properties?: unknown }).properties : null;
		if (!properties || typeof properties !== "object" || Object.keys(properties).length !== 1) return null;
		const all = fields();
		return all.length === 1 && all[0].type === "enum" && all[0].choices.length > 0 && all[0].choices.length <= 3
			? all[0]
			: null;
	};
	const set = (name: string, value: unknown) => setValues({ ...values(), [name]: value });

	return (
		<div class={s.approvalCard}>
			<div class={s.approvalText}>{props.request.message}</div>
			<For each={quickChoice() ? [] : fields()}>
				{(field) => (
					<label class={s.formField}>
						<span class={s.formLabel}>
							{field.label}
							{field.required ? " *" : ""}
						</span>
						<Switch>
							<Match when={field.type === "enum"}>
								<Select
									class={s.formInput}
									onChange={(event) => set(field.name, event.currentTarget.value)}
									value={String(values()[field.name] ?? "")}
								>
									<option value="" />
									<For each={field.choices}>{(choice) => <option value={choice}>{choice}</option>}</For>
								</Select>
							</Match>
							<Match when={field.type === "boolean"}>
								<CheckboxSwitch
									role="checkbox"
									checked={Boolean(values()[field.name])}
									onChange={(event) => set(field.name, event.currentTarget.checked)}
								/>
							</Match>
							<Match when={field.type === "number"}>
								<Input
									class={s.formInput}
									type="number"
									onInput={(event) => set(field.name, event.currentTarget.valueAsNumber)}
								/>
							</Match>
							<Match when={field.type === "string"}>
								<Input
									class={s.formInput}
									type="text"
									onInput={(event) => set(field.name, event.currentTarget.value)}
								/>
							</Match>
						</Switch>
					</label>
				)}
			</For>
			<div class={s.approvalActions}>
				<For each={quickChoice()?.choices ?? []}>
					{(choice) => (
						<Button type="button" onClick={() => props.onAccept(props.requestId, { [quickChoice()!.name]: choice })}>
							{choice === "trusted" ? "Trust" : choice === "untrusted" ? "Don't trust" : choice}
						</Button>
					)}
				</For>
				<Show when={!quickChoice()}>
					<Button type="button" onClick={() => props.onAccept(props.requestId, values())}>
						Submit
					</Button>
					<Button type="button" onClick={() => props.onDecline(props.requestId)}>
						Decline
					</Button>
				</Show>
				<Button type="button" onClick={() => props.onCancel(props.requestId)}>
					Cancel
				</Button>
			</div>
		</div>
	);
};

export interface InterventionTarget {
	kind: "terminal" | "preview";
	target: string;
}

function interventionOf(request: AcpCreateElicitationRequest): InterventionTarget | undefined {
	const meta = request._meta?.["it.straus.tuicommander/intervention"];
	if (!meta || typeof meta !== "object") return;
	const { kind, target } = meta as Partial<InterventionTarget>;
	if ((kind === "terminal" || kind === "preview") && typeof target === "string" && target.trim())
		return { kind, target };
}

const InterventionCard: Component<{
	message: string;
	target: InterventionTarget;
	open?: (target: InterventionTarget) => Promise<boolean>;
	wasOpened?: boolean;
	onOpened?: () => void;
	done: () => void;
	skip: () => void;
}> = (props) => {
	const [state, setState] = createSignal<"waiting" | "opening" | "open" | "unavailable">(
		props.wasOpened ? "open" : "waiting",
	);
	async function open() {
		setState("opening");
		try {
			if (await props.open?.(props.target)) {
				setState("open");
				props.onOpened?.();
			} else setState("unavailable");
		} catch {
			setState("unavailable");
		}
	}
	return (
		<div class={s.approvalCard}>
			<div class={s.approvalText}>{props.message}</div>
			<Show when={state() === "open"}>
				<p role="status">You are in control. Return here when you are done.</p>
			</Show>
			<Show when={state() === "unavailable" || !props.open}>
				<p role="status">The requested view is unavailable.</p>
			</Show>
			<div class={s.approvalActions}>
				<Button type="button" disabled={!props.open || state() === "opening"} onClick={() => void open()}>
					{props.target.kind === "terminal" ? "Open terminal" : "Open preview"}
				</Button>
				<Button type="button" disabled={state() !== "open"} onClick={props.done}>
					Done
				</Button>
				<Button type="button" onClick={props.skip}>
					Skip
				</Button>
			</div>
		</div>
	);
};

export interface InteractionsProps {
	interactions: () => AcpPendingInteraction[];
	focusRequestId?: AcpHostRequestId;
	interventionWasOpened?: (id: AcpHostRequestId) => boolean;
	onInterventionOpened?: (id: AcpHostRequestId) => void;
	onOpenIntervention?: (target: InterventionTarget) => Promise<boolean>;
	onPermission: (requestId: AcpHostRequestId, optionId: string) => void;
	onPermissionDismissed: (requestId: AcpHostRequestId) => void;
	onElicitationAccepted: (requestId: AcpHostRequestId, content: Record<string, unknown>) => void;
	onElicitationDeclined: (requestId: AcpHostRequestId) => void;
	onElicitationCancelled: (requestId: AcpHostRequestId) => void;
}

const InteractionTarget: Component<{ selected: boolean; children: JSX.Element }> = (props) => {
	let target!: HTMLDivElement;
	createEffect(() => {
		if (!props.selected) return;
		target.focus({ preventScroll: true });
		target.scrollIntoView?.({ block: "nearest" });
	});
	return (
		<div ref={target} tabIndex={props.selected ? -1 : undefined} data-linked-request={props.selected || undefined}>
			{props.children}
		</div>
	);
};

export const Interactions: Component<InteractionsProps> = (props) => (
	<For each={props.interactions()}>
		{(interaction) => (
			<InteractionTarget selected={props.focusRequestId === interaction.requestId}>
				<Switch>
					<Match when={interaction.kind === "permission" && interaction}>
						{(permission) => (
							<PermissionCard
								requestId={permission().requestId}
								request={permission().request as AcpRequestPermissionRequest}
								onAnswer={props.onPermission}
								onDismiss={props.onPermissionDismissed}
							/>
						)}
					</Match>
					{/* `form` is the only mode this client advertised, so it is the only
				    one drawn. Anything else is answered `cancel` in Rust and must
				    never reach a person as a form they cannot fill in. */}
					<Match when={interaction.kind === "elicitation" && interaction.request.mode === "form" && interaction}>
						{(elicitation) => (
							<Show
								when={interventionOf(elicitation().request)}
								fallback={
									<ElicitationCard
										requestId={elicitation().requestId}
										request={elicitation().request as AcpCreateElicitationRequest}
										onAccept={props.onElicitationAccepted}
										onDecline={props.onElicitationDeclined}
										onCancel={props.onElicitationCancelled}
									/>
								}
							>
								{(target) => (
									<InterventionCard
										message={elicitation().request.message}
										target={target()}
										open={props.onOpenIntervention}
										wasOpened={props.interventionWasOpened?.(elicitation().requestId)}
										onOpened={() => props.onInterventionOpened?.(elicitation().requestId)}
										done={() => props.onElicitationAccepted(elicitation().requestId, {})}
										skip={() => props.onElicitationDeclined(elicitation().requestId)}
									/>
								)}
							</Show>
						)}
					</Match>
				</Switch>
			</InteractionTarget>
		)}
	</For>
);

export const LinkedRequestStatus: Component<{ receipt?: AcpAnsweredRequest; unavailable: boolean }> = (props) => (
	<Show
		when={props.receipt}
		fallback={
			<Show when={props.unavailable}>
				<p role="status">This request is no longer available.</p>
			</Show>
		}
	>
		{(receipt) => <p role="status">{requestOutcome(receipt())}</p>}
	</Show>
);

export const InterventionReceipts: Component<{ receipts: AcpAnsweredRequest[]; except?: AcpHostRequestId }> = (
	props,
) => (
	<For each={props.receipts}>
		{(receipt) => (
			<Show when={receipt.requestId !== props.except}>
				<p role="status">{requestOutcome(receipt)}</p>
			</Show>
		)}
	</For>
);

function requestOutcome(receipt: AcpAnsweredRequest): string {
	if (receipt.receipt) {
		const { at, source, choice } = receipt.receipt;
		const time = new Date(at).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
		if (receipt.receipt.intervention && choice) return `${choice} by you · from ${source} · ${time}`;
		return choice ? `Answered from ${source} at ${time}: ${choice}` : `Closed from ${source} at ${time}.`;
	}
	if (receipt.kind === "permissionSettled") {
		return receipt.outcome.outcome === "cancelled" ? "This request was closed." : "This request was already answered.";
	}
	return receipt.action.action === "cancel" ? "This request was closed." : "This request was already answered.";
}
