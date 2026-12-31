import { type Component, createEffect, createSignal, createUniqueId, For, on, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { workflowsUi } from "../../stores/workflowsUi";
import { HttpRpcError } from "../../transport";
import { cx } from "../../utils/cx";
import { hasErrorCode } from "../../utils/errorCode";
import { randomUuid } from "../../utils/randomId";
import { shellJoin, shellSplit } from "../../utils/shellSplit";
import { Button } from "../ui/Button";
import { CopyText } from "../ui/CopyText";
import { Disclosure } from "../ui/Disclosure";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { type BadgeVariant, StatusBadge } from "../ui/StatusBadge";
import { Switch } from "../ui/Switch";
import type { NeutralTriggerBinding } from "../WorkflowDesigner/triggerTypes";
import s from "./StoriesDialog.module.css";

interface DeliveryLimit {
	bot_id: string | null;
	limit: {
		id: string;
		revision: number;
		/** The bot may push and open the pull request; absent when off. */
		publish?: boolean;
		/** The review workflow that the bot may start, at the allowed revision. */
		review?: { binding: string; revision: number };
	} | null;
	publication: { id: string; revision: number } | null;
	allowed: boolean;
	commands: Record<string, string[] | null>;
	/** The local branch that gets a finished delivery; absent without a merge. */
	target_branch?: string;
}

interface DeliveryRun {
	run_id: string;
	key: string;
	status: { type: string; outcome?: string; reason?: string; diagnostic?: string };
	/** False while a running run waits for a resume after a restart. */
	bound: boolean;
	/** Why a blocked run stopped. */
	reason?: string | null;
	/** Only a delivered run has one. */
	result?: { branch: string } | null;
}

/** The end of a delivery branch tells two runs of one story apart, so it stays visible. */
const BRANCH_END = 9;

const runBadge = (run: DeliveryRun): { label: string; variant: BadgeVariant } => {
	if (run.status.type === "running")
		return run.bound
			? { label: t("stories.delivery.running", "Running"), variant: "info" }
			: { label: t("stories.delivery.waitingResume", "Waiting for resume"), variant: "warning" };
	const outcome = run.status.outcome ?? run.status.type;
	if (outcome === "delivered") return { label: t("stories.delivery.delivered", "Delivered"), variant: "success" };
	if (outcome === "blocked") return { label: t("stories.delivery.blocked", "Blocked"), variant: "error" };
	return {
		label: outcome.charAt(0).toUpperCase() + outcome.slice(1),
		variant: run.status.type === "completed" ? "default" : "error",
	};
};

/** "ego, read-only" for a command whose sandbox is known, else the program alone. */
const commandInWords = (argv: string[]): string => {
	const program = argv[0]?.split(/[\\/]/).pop() ?? "";
	const sandbox = argv[argv.indexOf("--sandbox") + 1];
	if (sandbox === "workspace") return t("stories.delivery.canEdit", "{program}, can edit files", { program });
	if (sandbox === "ro") return t("stories.delivery.readOnly", "{program}, read-only", { program });
	return program;
};

/** One permission of the Orchestrator with its effect in plain words. */
const DeliverySwitch: Component<{
	title: string;
	help: string;
	checked: boolean;
	disabled: boolean;
	onChange: (on: boolean) => void;
}> = (props) => {
	const id = createUniqueId();
	return (
		<div class={s.deliverySwitch}>
			<div>
				<label for={id}>{props.title}</label>
				<p id={`${id}-help`} class={s.deliveryHelp}>
					{props.help}
				</p>
			</div>
			<Switch
				id={id}
				aria-describedby={`${id}-help`}
				checked={props.checked}
				disabled={props.disabled}
				onChange={(event) => {
					const input = event.currentTarget;
					props.onChange(input.checked);
					// The switch shows the saved permission, also after a refusal.
					input.checked = props.checked;
				}}
			/>
		</div>
	);
};

const reviewKey = (binding: string, revision: number) => `${revision}:${binding}`;

/** Runs the plan and story delivery workflow for one story and lists its runs. The
 *  backend installs the workflow on first use, owns the story snapshot and the run link. */
export const StoryDelivery: Component<{ project: string; connectionId?: string | null; storyId: string }> = (props) => {
	const [limit, setLimit] = createSignal<DeliveryLimit>();
	const [runs, setRuns] = createSignal<DeliveryRun[]>([]);
	const [busy, setBusy] = createSignal(false);
	const [error, setError] = createSignal("");
	const [updatedScripts, setUpdatedScripts] = createSignal<string[]>([]);
	const [needsVerification, setNeedsVerification] = createSignal(false);
	const [branches, setBranches] = createSignal<string[]>([]);
	const [reviews, setReviews] = createSignal<NeutralTriggerBinding[]>([]);
	/** Review and merge is switched on, but the Owner has not chosen the workflow yet. */
	const [choosingReview, setChoosingReview] = createSignal(false);
	/** Edits of the Owner; undefined shows the published value. */
	const [editedCommand, setEditedCommand] = createSignal<string>();
	const [editedTarget, setEditedTarget] = createSignal<string>();
	const publishedCommand = () => shellJoin(limit()?.commands.verify ?? []);
	const publishedTarget = () => limit()?.target_branch ?? "";
	const testCommand = () => editedCommand() ?? publishedCommand();
	const target = () => editedTarget() ?? publishedTarget();
	const commandChanged = () => testCommand().trim() !== publishedCommand();
	const targetChanged = () => target() !== publishedTarget();
	const publishes = () => limit()?.limit?.publish === true;
	const reviewsAndMerges = () => choosingReview() || !!limit()?.limit?.review;
	/** The allowed workflow, or empty when it changed after the permission. */
	const review = () => {
		const allowed = limit()?.limit?.review;
		const known = reviews().some((it) => it.draft.id === allowed?.binding && it.revision === allowed.revision);
		return allowed && known ? reviewKey(allowed.binding, allowed.revision) : "";
	};
	const installed = () => !!limit()?.publication;
	/** The published policy skips the tests, by a choice of the user. */
	const testsOff = () => installed() && limit()?.commands.verify === null;
	const changed = () => installed() && (commandChanged() || targetChanged());
	const needsTestCommand = () => needsVerification() || limit()?.publication === null;
	const missingCommand = () => needsTestCommand() && !testCommand().trim();
	/** What the first run, the first permission and Save publish. */
	const settings = () => ({
		...(needsTestCommand() || commandChanged() ? { verify_command: shellSplit(testCommand()) } : {}),
		...(targetChanged() ? { target_branch: target() } : {}),
	});
	const targets = () => {
		// Deliveries make these branches; each one holds a single result.
		const names = branches().filter((name) => !name.startsWith("delivery/"));
		return publishedTarget() && !names.includes(publishedTarget()) ? [publishedTarget(), ...names] : names;
	};
	const id = createUniqueId();
	let request = 0;
	const ownerArgs = props.connectionId === undefined ? ([] as const) : ([props.connectionId] as const);
	const call = (action: Record<string, unknown>) =>
		invoke<{ type: string; value: unknown }>(
			"workflow_neutral_action",
			{ project: props.project, action },
			...ownerArgs,
		);
	const showUpdates = (value: unknown) =>
		setUpdatedScripts((value as { updated_scripts?: string[] }).updated_scripts ?? []);
	const fail = (cause: unknown) => {
		const verification = hasErrorCode(cause, "delivery_verification_required");
		setNeedsVerification(verification);
		appLogger.warn("store", "Stories: delivery workflow action failed", { error: String(cause) });
		if (verification) setEditedCommand("");
		else
			setError(cause instanceof HttpRpcError ? cause.detail : cause instanceof Error ? cause.message : String(cause));
	};
	async function load(): Promise<void> {
		const current = ++request;
		const runs = call({ action: "delivery_runs", story: props.storyId })
			.then((reply) => {
				if (reply.type !== "delivery_runs") throw new Error("Invalid delivery runs response");
				if (current === request) setRuns(reply.value as DeliveryRun[]);
			})
			.catch((cause) => {
				if (current === request) fail(cause);
			});
		const permission = call({ action: "delivery_limit" })
			.then((reply) => {
				if (reply.type !== "delivery_limit") throw new Error("Invalid delivery limit response");
				if (current === request) setLimit(reply.value as DeliveryLimit);
			})
			.catch((cause) => {
				if (current === request) fail(cause);
			});
		const names = invoke<string[]>("list_local_branches", { repoPath: props.project }, ...ownerArgs)
			.then((reply) => {
				if (current === request) setBranches(reply);
			})
			.catch((cause) => {
				if (current === request) fail(cause);
			});
		const bindings = call({ action: "trigger_bindings" })
			.then((reply) => {
				if (reply.type !== "trigger_bindings") throw new Error("Invalid trigger bindings response");
				if (current !== request) return;
				setReviews(
					(reply.value as NeutralTriggerBinding[]).filter(
						({ draft }) => draft.source === "github" && draft.kind === "pull_request",
					),
				);
			})
			.catch((cause) => {
				if (current === request) fail(cause);
			});
		await Promise.all([runs, permission, names, bindings]);
	}
	createEffect(
		on(
			() => [props.project, props.storyId],
			() => {
				setLimit(undefined);
				setRuns([]);
				setError("");
				setUpdatedScripts([]);
				setNeedsVerification(false);
				setEditedCommand(undefined);
				setEditedTarget(undefined);
				setBranches([]);
				setReviews([]);
				setChoosingReview(false);
				void load();
			},
		),
	);
	async function settled(saved: boolean): Promise<void> {
		await load();
		if (!saved) return;
		setNeedsVerification(false);
		setEditedCommand(undefined);
		setEditedTarget(undefined);
	}
	/** A new key starts a run; an existing key resumes that run. */
	async function start(key: string, isNew = true): Promise<void> {
		if (busy()) return;
		setBusy(true);
		setError("");
		try {
			const reply = await call({
				action: "start_delivery",
				story: props.storyId,
				key,
				...(isNew ? settings() : {}),
			});
			if (reply.type !== "inspection") throw new Error("Invalid delivery start response");
			showUpdates(reply.value);
			await settled(isNew);
		} catch (cause) {
			fail(cause);
		} finally {
			setBusy(false);
		}
	}
	async function setPermission(allow: boolean): Promise<void> {
		if (busy()) return;
		setBusy(true);
		setError("");
		try {
			const reply = await call({
				action: "delivery_limit",
				allow,
				expected_revision: limit()?.publication?.revision ?? 0,
				...(allow ? settings() : {}),
			});
			if (reply.type !== "delivery_limit") throw new Error("Invalid delivery permission response");
			showUpdates(reply.value);
			await settled(allow);
		} catch (cause) {
			fail(cause);
			// A refused Allow can leave a newer revision (saving the test command publishes one): show it.
			await load();
		} finally {
			setBusy(false);
		}
	}
	/** What the bot may write to GitHub alone. The first time, publishing adds a step in
	 *  a new revision, which the Owner must allow like any other. */
	async function setPublication(change: {
		publish?: boolean;
		review_binding?: string;
		review_revision?: number;
	}): Promise<void> {
		if (busy()) return;
		setBusy(true);
		setError("");
		try {
			const reply = await call({ action: "delivery_publication", ...change });
			if (reply.type !== "delivery_limit") throw new Error("Invalid delivery permission response");
			if (change.publish) setEditedTarget(undefined);
			if (change.review_binding !== undefined) setChoosingReview(false);
		} catch (cause) {
			fail(cause);
		} finally {
			await load();
			setBusy(false);
		}
	}
	const allowReview = (binding: NeutralTriggerBinding) =>
		setPublication({ review_binding: binding.draft.id, review_revision: binding.revision });
	function switchReview(on: boolean): void {
		const [only, ...others] = reviews();
		if (!on && !limit()?.limit?.review) setChoosingReview(false);
		else if (!on) void setPublication({ review_binding: "" });
		else if (only && !others.length) void allowReview(only);
		else setChoosingReview(true);
	}
	const command = (name: string) => {
		const argv = limit()?.commands[name];
		return argv ? shellJoin(argv) : t("stories.delivery.notRun", "Not run");
	};
	const permissionText = (permission: DeliveryLimit) =>
		permission.allowed
			? t("stories.delivery.allowed", "The Orchestrator may start this workflow.")
			: permission.limit && permission.publication
				? t("stories.delivery.notAllowedRevision", "The Orchestrator may not start revision {revision} yet.", {
						revision: String(permission.publication.revision),
					})
				: t("stories.delivery.notAllowed", "The Orchestrator may not start this workflow.");
	return (
		<section aria-label={t("stories.delivery.title", "Delivery workflow")}>
			<div class={cx(s.detailHeader, s.deliveryHeading)}>
				<h4>{t("stories.delivery.title", "Delivery workflow")}</h4>
				<Button variant="hint" disabled={busy()} onClick={() => void load()}>
					{t("stories.refreshPlans", "Refresh")}
				</Button>
			</div>
			<Show when={limit()}>
				{(permission) => (
					<>
						<Show when={testsOff()}>
							<p role="status" class={s.deliveryTestsOff}>
								{t("stories.delivery.testsOff", "Tests are off: a delivery of this project does not run them.")}
								{/* Save needs an Orchestrator. */}
								<Show when={permission().bot_id}>
									{" "}
									{t("stories.delivery.testsOffHint", "Enter a test command to turn them on.")}
								</Show>
							</p>
						</Show>
						<div class={cx(s.dependencyRow, s.deliveryPermission)}>
							<span>{permissionText(permission())}</span>
							<Button
								size="compact"
								disabled={busy() || !permission().bot_id || (!permission().allowed && (changed() || missingCommand()))}
								onClick={() => void setPermission(!permission().allowed)}
							>
								{permission().allowed
									? t("stories.delivery.stopAllowing", "Stop allowing")
									: t("stories.delivery.allow", "Allow")}
							</Button>
						</div>
						<DeliverySwitch
							title={t("stories.delivery.publish", "Push and open a pull request")}
							help={t(
								"stories.delivery.publishHelp",
								"The Orchestrator pushes the reviewed commit to its delivery branch, opens the pull request and adds reviewed fixes to it.",
							)}
							checked={publishes()}
							disabled={busy() || !permission().limit}
							onChange={(on) => void setPublication({ publish: on })}
						/>
						<DeliverySwitch
							title={t("stories.delivery.reviewMerge", "Review and merge")}
							help={t(
								"stories.delivery.reviewMergeHelp",
								"The review workflow reruns failed checks once, updates the branch and merges the commit it reviewed, after green checks. A pull request from a delivery needs an approval on GitHub only if the repository requires one or someone else pushed to it; any other pull request always needs one.",
							)}
							checked={reviewsAndMerges()}
							disabled={busy() || !permission().limit}
							onChange={switchReview}
						/>
						<dl class={cx(s.metadata, s.deliverySettings)}>
							<Show when={reviewsAndMerges()}>
								<dt>
									<label for={`${id}-review`}>{t("stories.delivery.reviewWith", "Review with")}</label>
								</dt>
								<dd>
									<Select
										id={`${id}-review`}
										compact
										class={s.deliveryField}
										value={review()}
										disabled={busy() || !reviews().length}
										onChange={(event) => {
											const key = event.currentTarget.value;
											// The field shows the saved permission, also after a refusal.
											event.currentTarget.value = review();
											const chosen = reviews().find((it) => reviewKey(it.draft.id, it.revision) === key);
											if (chosen) void allowReview(chosen);
										}}
									>
										<Show when={!review()}>
											<option value="" disabled>
												{reviews().length
													? t("stories.delivery.chooseReview", "Choose a workflow")
													: t("stories.delivery.noReview", "No pull request trigger in the Designer")}
											</option>
										</Show>
										<For each={reviews()}>
											{(it) => (
												<option value={reviewKey(it.draft.id, it.revision)}>
													{t("stories.delivery.reviewOption", "{name}, revision {revision}", {
														name: it.draft.id,
														revision: String(it.revision),
													})}
												</option>
											)}
										</For>
									</Select>
									<Show when={permission().limit?.review && !review()}>
										<p class={s.deliveryHelp}>
											{t("stories.delivery.reviewChanged", "The allowed workflow changed. Choose it again.")}
										</p>
									</Show>
								</dd>
							</Show>
							<dt>{t("stories.delivery.implement", "Implement")}</dt>
							<dd>{commandInWords(permission().commands.implement ?? [])}</dd>
							<dt>{t("stories.delivery.review", "Review")}</dt>
							<dd>{commandInWords(permission().commands.review ?? [])}</dd>
							<dt>
								<label for={`${id}-tests`}>{t("stories.delivery.tests", "Tests")}</label>
							</dt>
							<dd>
								<Input
									id={`${id}-tests`}
									compact
									class={s.deliveryField}
									placeholder={testsOff() ? t("stories.delivery.notRun", "Not run") : "make check"}
									value={testCommand()}
									disabled={busy()}
									onInput={(event) => setEditedCommand(event.currentTarget.value)}
								/>
							</dd>
							<dt>
								<label for={`${id}-target`}>{t("stories.delivery.mergeInto", "Merge into")}</label>
							</dt>
							<dd>
								<Select
									id={`${id}-target`}
									compact
									class={s.deliveryField}
									value={target()}
									disabled={busy() || publishes()}
									onChange={(event) => setEditedTarget(event.currentTarget.value)}
								>
									<option value="">{t("stories.delivery.doNotMerge", "Do not merge")}</option>
									<For each={targets()}>{(name) => <option value={name}>{name}</option>}</For>
								</Select>
								<Show when={publishes()}>
									<p class={s.deliveryHelp}>{t("stories.delivery.mergeOff", "Off while pull requests are on.")}</p>
								</Show>
							</dd>
							<Show when={changed()}>
								<dt />
								<dd>
									<Button
										size="compact"
										data-ready
										disabled={busy() || !permission().bot_id || !testCommand().trim()}
										onClick={() => void setPermission(true)}
									>
										{t("stories.delivery.save", "Save")}
									</Button>
									<p class={s.deliveryHelp}>
										{t("stories.delivery.saveHint", "Saving makes revision {revision}.", {
											revision: String((permission().publication?.revision ?? 0) + 1),
										})}
										<Show when={permission().limit}>
											{" "}
											{t("stories.delivery.saveAllowHint", "You must allow the Orchestrator again.")}
										</Show>
									</p>
								</dd>
							</Show>
							<Show when={missingCommand()}>
								<dt />
								<dd>
									<p class={s.deliveryHelp}>
										{t(
											"stories.delivery.verificationHint",
											"Enter the test command to run or allow this workflow. It must install its own dependencies.",
										)}
									</p>
								</dd>
							</Show>
						</dl>
						<Show when={permission().publication}>
							{(publication) => (
								<Disclosure
									class={s.deliveryCommands}
									summary={t("stories.delivery.exactCommands", "Exact commands, revision {revision}", {
										revision: String(publication().revision),
									})}
								>
									<dl class={s.metadata}>
										<dt>{t("stories.delivery.implement", "Implement")}</dt>
										<dd>
											<code>{command("implement")}</code>
										</dd>
										<dt>{t("stories.delivery.review", "Review")}</dt>
										<dd>
											<code>{command("review")}</code>
										</dd>
										<dt>{t("stories.delivery.tests", "Tests")}</dt>
										<dd>
											<code>{command("verify")}</code>
										</dd>
									</dl>
								</Disclosure>
							)}
						</Show>
					</>
				)}
			</Show>
			<div class={cx(s.inline, s.deliveryActions)}>
				<Button
					variant="primary"
					size="compact"
					disabled={busy() || !limit() || changed() || missingCommand()}
					onClick={() => void start(randomUuid())}
				>
					{t("stories.delivery.run", "Run delivery workflow")}
				</Button>
				<Button variant="ghost" size="compact" onClick={() => workflowsUi.open(props.project)}>
					{t("stories.delivery.edit", "Edit in Designer")}
				</Button>
			</div>
			<Show when={updatedScripts().length}>
				<p role="status" class={s.muted}>
					{t(
						"stories.delivery.updatedScripts",
						"Updated scripts: {scripts}. Review the new revision before allowing bot delivery.",
						{
							scripts: updatedScripts().join(", "),
						},
					)}
				</p>
			</Show>
			<Show when={error()}>
				<p role="alert" class={s.error}>
					{error()}
				</p>
			</Show>
			<p class={cx(s.eyebrow, s.deliveryRuns)}>{t("stories.delivery.runs", "Runs")}</p>
			<Show
				when={runs().length}
				fallback={<p class={s.muted}>{t("stories.delivery.none", "No delivery runs for this story.")}</p>}
			>
				<ul class={s.criteria}>
					<For each={runs()}>
						{(run) => (
							<li>
								<div class={s.dependencyRow}>
									<code class={s.path}>{run.run_id.slice(0, 8)}</code>
									<Show when={run.status.type === "running" && !run.bound}>
										<Button size="compact" disabled={busy()} onClick={() => void start(run.key, false)}>
											{t("stories.delivery.resume", "Resume")}
										</Button>
									</Show>
									<Show when={run.result?.branch}>
										{(branch) => (
											<CopyText text={branch()} class={s.deliveryBranch}>
												<span class={s.branchName}>
													<span>{branch().slice(0, -BRANCH_END)}</span>
													<span>{branch().slice(-BRANCH_END)}</span>
												</span>
											</CopyText>
										)}
									</Show>
									<StatusBadge {...runBadge(run)} />
								</div>
								<Show when={run.reason ?? run.status.reason ?? run.status.diagnostic}>
									{(reason) => <p class={s.muted}>{reason()}</p>}
								</Show>
							</li>
						)}
					</For>
				</ul>
			</Show>
		</section>
	);
};
