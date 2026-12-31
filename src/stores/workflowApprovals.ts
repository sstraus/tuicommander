import { createSignal } from "solid-js";
import { neutralClient } from "../components/WorkflowDesigner/neutralClient";
import type { Approval, Inspection } from "../components/WorkflowDesigner/neutralInspectionTypes";
import { invoke } from "../invoke";
import { subscribeEvents, type Unsubscribe } from "../transport";
import { randomUuid } from "../utils/randomId";
import { activityStore } from "./activityStore";
import { appLogger } from "./appLogger";
import { notificationsStore } from "./notifications";
import { toastsStore } from "./toasts";

export interface WorkflowApproval {
	id: string;
	project: string;
	run: string;
	name: string;
	sequence: number;
	expiresAtClient: number;
	approval: Approval;
}
const [pending, setPending] = createSignal<WorkflowApproval[]>([]);
const [selected, setSelected] = createSignal<string>();
/** The user asked for the selected question, so its text field may take the focus. */
const [openedByUser, setOpenedByUser] = createSignal(false);
/** Returns false when no pending approval matches the target. */
function openApproval(target: string | Pick<WorkflowApproval, "project" | "run"> | undefined, byUser = true): boolean {
	const id =
		typeof target === "object"
			? pending().find((q) => q.project === target.project && q.run === target.run)?.id
			: target;
	if (id) toastsStore.removeGroup(id);
	setOpenedByUser(byUser);
	setSelected(id);
	return id !== undefined;
}
export const workflowApprovals = {
	pending,
	selected: () => pending().find((q) => q.id === selected()),
	open: (target: Parameters<typeof openApproval>[0]) => openApproval(target),
	openedByUser,
	consumeFocus: () => setOpenedByUser(false),
};
let subscriptionEpoch = 0;
/** One inspect per run at a time; events that arrive meanwhile ask for one more. */
const refreshes = new Map<string, { again: boolean; done: Promise<void> }>();

function report(cause: unknown) {
	appLogger.warn("app", "Could not refresh workflow approvals", cause);
}
function apply(project: string, run: string, inspection: Inspection) {
	const prefix = `workflow-approval:${project}:${run}:`;
	const previous = pending().filter((q) => q.id.startsWith(prefix));
	const retainedIds = activityStore
		.getActive()
		.filter((item) => item.id.startsWith(prefix))
		.map((item) => item.id);
	const current = (inspection.progress?.approvals ?? []).map(
		(approval): WorkflowApproval => ({
			id: `${prefix}${approval.key.digest}:${approval.question.revision}`,
			project,
			run,
			approval,
			sequence: Number(inspection.snapshot.sequence),
			expiresAtClient:
				Date.now() + Math.max(1000, approval.question.deadline_ms - (inspection.progress?.server_now_ms ?? Date.now())),
			name: inspection.progress?.name ?? "Workflow",
		}),
	);
	for (const id of new Set([...retainedIds, ...previous.map((q) => q.id)]))
		if (!current.some((q) => q.id === id)) {
			activityStore.removeItem(id);
			toastsStore.removeGroup(id);
		}
	setPending((all) => [...all.filter((q) => !q.id.startsWith(prefix)), ...current]);
	for (const question of current) {
		const open = () => void openApproval(question.id);
		activityStore.addItem({
			id: question.id,
			pluginId: "core",
			sectionId: "messages",
			title: `${question.name} needs approval`,
			icon: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0zm-1 3h2v6H7zm0 8h2v2H7z"/></svg>',
			subtitle: `${run} · ${question.approval.question.title.split("\n", 1)[0]}`,
			severity: "warn",
			dismissible: false,
			repoPath: project,
			onClick: open,
		});
		if (previous.some((q) => q.id === question.id)) continue;
		toastsStore.add(
			`${question.name} needs approval`,
			`${run} · ${question.approval.question.title.split("\n", 1)[0]}`,
			"warn",
			false,
			{ label: "Review approval", onClick: open },
			undefined,
			project,
			undefined,
			false,
			{ dismissGroup: question.id },
		);
		void notificationsStore.play("attention").catch(report);
		// A real dialog is also available when the Workflows space is closed.
		if (!selected()) openApproval(question.id, false);
	}
	if (selected() && !pending().some((q) => q.id === selected())) openApproval(pending()[0]?.id, false);
}
/** Remove every approval, activity item and toast whose id `matches`. */
function clearApprovals(matches: (id: string) => boolean) {
	const ids = new Set([...activityStore.getActive().map((item) => item.id), ...pending().map((q) => q.id)]);
	for (const id of ids)
		if (matches(id)) {
			activityStore.removeItem(id);
			toastsStore.removeGroup(id);
		}
	setPending((all) => all.filter((q) => !matches(q.id)));
	if (selected() && !pending().some((q) => q.id === selected())) openApproval(pending()[0]?.id, false);
}
export function refreshWorkflowApproval(project: string, run: string): Promise<void> {
	const key = `${project}:${run}`;
	const running = refreshes.get(key);
	if (running) {
		running.again = true;
		return running.done;
	}
	const entry = { again: false, done: Promise.resolve() };
	entry.done = (async () => {
		try {
			let failure: { cause: unknown } | undefined;
			do {
				entry.again = false;
				const epoch = subscriptionEpoch;
				try {
					const result = await neutralClient(() => project)(
						{ action: "inspect", run_id: run, after_sequence: 0, limit: 1 },
						"inspection",
					);
					failure = undefined;
					if (epoch === subscriptionEpoch) apply(project, run, result);
				} catch (cause) {
					// A queued refresh still runs: only the outcome of the last inspect counts.
					failure = { cause };
				}
			} while (entry.again);
			if (failure) throw failure.cause;
		} finally {
			refreshes.delete(key);
		}
	})();
	refreshes.set(key, entry);
	return entry.done;
}
async function restore(epoch: number) {
	await activityStore.hydrate();
	if (epoch !== subscriptionEpoch) return;
	const document = await invoke<{ repos?: Record<string, { path?: string }> }>("load_repositories");
	if (epoch !== subscriptionEpoch) return;
	const projects = Object.keys(document?.repos ?? {});
	// A persisted approval of a project no longer registered is never inspected again.
	// A document without a repository map says nothing about which projects exist.
	if (document?.repos)
		clearApprovals(
			(id) => id.startsWith("workflow-approval:") && !projects.some((p) => id.startsWith(`workflow-approval:${p}:`)),
		);
	for (const project of projects) {
		if (epoch !== subscriptionEpoch) return;
		try {
			const runs = await neutralClient(() => project)({ action: "list_runs" }, "runs");
			if (epoch !== subscriptionEpoch) return;
			const waiting = new Set(runs.filter((r) => r.waiting_on_approval).map((r) => r.id));
			const remembered = new Set<string>();
			for (const old of pending().filter((q) => q.project === project)) remembered.add(old.run);
			const prefix = `workflow-approval:${project}:`;
			for (const item of activityStore.getActive())
				if (item.id.startsWith(prefix)) remembered.add(item.id.slice(prefix.length).split(":")[0]);
			await Promise.all([
				...[...waiting].map((id) => refreshWorkflowApproval(project, id)),
				// A remembered run the backend no longer reports waiting and cannot inspect
				// was purged: nothing else would ever clear its non-dismissible item.
				...[...remembered]
					.filter((id) => !waiting.has(id))
					.map((id) =>
						refreshWorkflowApproval(project, id).catch((cause) => {
							if (epoch === subscriptionEpoch) clearApprovals((itemId) => itemId.startsWith(`${prefix}${id}:`));
							report(cause);
						}),
					),
			]);
		} catch (cause) {
			report(cause);
		}
	}
}
export async function subscribeWorkflowApprovals(): Promise<Unsubscribe> {
	let disposed = false;
	const epoch = ++subscriptionEpoch;
	const stop = await subscribeEvents(
		{
			"workflow-run-changed": (raw) => {
				const event = raw as { repo_path?: string; payload?: { runId?: string }; __tuic_origin?: unknown };
				// DEFERRED (2026-11-20) — cross-daemon approvals need connection-owned routing.
				// Each daemon's desktop/browser/mobile clients already consume its local events.
				if (event?.__tuic_origin !== undefined) return;
				if (event?.repo_path && event.payload?.runId)
					void refreshWorkflowApproval(event.repo_path, event.payload.runId).catch(report);
			},
		},
		{
			onResync: () => {
				if (!disposed) void restore(epoch).catch(report);
			},
		},
	);
	void restore(epoch).catch(report);
	return () => {
		disposed = true;
		if (subscriptionEpoch === epoch) subscriptionEpoch++;
		stop();
	};
}
export async function answerWorkflowApproval(
	question: WorkflowApproval,
	accept: boolean,
	reason?: string,
): Promise<void> {
	const { approval, project, run, sequence } = question;
	const call = neutralClient(() => project);
	try {
		await call(
			approval.operator_request
				? {
						action: "operator_answer",
						run_id: run,
						command_id: randomUuid(),
						expected_sequence: sequence,
						key: approval.key,
						revision: approval.question.revision,
						answer: {
							request: approval.operator_request,
							accept,
							reason: reason ?? (accept ? "Approved by user" : "Declined by user"),
						},
					}
				: {
						action: "answer",
						run_id: run,
						command_id: randomUuid(),
						expected_sequence: sequence,
						key: approval.key,
						revision: approval.question.revision,
						approved: accept,
					},
			"inspection",
		);
	} finally {
		await refreshWorkflowApproval(project, run);
	}
}
