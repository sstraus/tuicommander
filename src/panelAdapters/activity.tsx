import { type Component, createEffect, createSignal, onMount } from "solid-js";
import {
	ActivityDashboard,
	reconcileTerminalRows,
	statusClasses,
	type TerminalRow,
} from "../components/ActivityDashboard/ActivityDashboard";
import { initPanelWindow } from "../hooks/initPanelWindow";
import { invoke } from "../invoke";
import type { PanelAdapter } from "../panelRouter";
import { activityDashboardStore } from "../stores/activityDashboard";
import { automationsUi } from "../stores/automations";
import { globalWorkspaceStore } from "../stores/globalWorkspace";
import { terminalsStore } from "../stores/terminals";
import { getSessionConnection } from "../transportRuntime";
import { type ActivitySnapshot, buildActivitySnapshot, terminalStatusLabel } from "../utils/activitySnapshot";
import { navigateToTerminal } from "../utils/navigateToTerminal";
import { createPanelSyncReceiver } from "../utils/panelSync";
import { isWorkingActivity } from "../utils/terminalVisualState";

/** The detached panel re-serializes this snapshot once a second and the payload
 *  crosses a postMessage boundary, so every tick arrives as brand-new objects
 *  even when nothing changed. Pass the rows from the previous tick so unchanged
 *  ones keep their identity — see `reconcileTerminalRows`. */
export function snapshotToRows(snap: ActivitySnapshot, prev?: readonly TerminalRow[]): TerminalRow[] {
	const rows = snap.terminals.map(
		(t): TerminalRow => ({
			id: t.id,
			name: t.name,
			project: t.project,
			projectColor: undefined,
			agent: t.agentType || "shell",
			status: terminalStatusLabel(t.activity, statusClasses),
			isWorking: isWorkingActivity(t.activity),
			lastDataAt: t.lastDataAt,
			idleSince: t.idleSince,
			lastPrompt: t.lastPrompt,
			agentIntent: t.agentIntent,
			currentTask: t.currentTask,
			activeSubTasks: t.activeSubTasks,
			isActive: t.isActive,
			isPromoted: t.isPromoted,
			subAgentTag: t.subAgentTag,
			lastError: t.lastError,
			canContinue: t.canContinue,
			isBackground: t.isBackground,
			sessionId: t.sessionId,
			connectionId: t.connectionId,
		}),
	);
	return reconcileTerminalRows(rows, prev);
}

const DetachedActivityDashboard: Component<{ params: URLSearchParams }> = () => {
	const { state, emitAction } = createPanelSyncReceiver<ActivitySnapshot>("activity");
	const [rows, setRows] = createSignal<TerminalRow[]>([]);

	onMount(() => {
		void initPanelWindow();
	});

	createEffect(() => {
		const snap = state();
		if (snap) setRows((prev) => snapshotToRows(snap, prev));
	});

	return (
		<ActivityDashboard
			embedded
			terminals={rows}
			onOpenSession={(sessionId, connectionId) => void emitAction("attention-session", { sessionId, connectionId })}
			onOpenRun={(id) => void emitAction("open-run", { id })}
			onOpenRuns={() => void emitAction("open-runs", {})}
			onSelect={(id) => void emitAction("navigate", { termId: id })}
			onPromote={(id) => void emitAction("promote", { termId: id })}
		/>
	);
};

export const activityPanelAdapter: PanelAdapter = {
	id: "activity",
	title: "Activity Dashboard",
	defaultSize: { width: 550, height: 650 },
	toggle: () => activityDashboardStore.toggle(),
	onDetach: () => activityDashboardStore.close(),
	syncIntervalMs: 1000,
	serialize: buildActivitySnapshot,
	handleAction(action: string, data: unknown) {
		const d = data as Record<string, unknown> | null;
		if (action === "attention-session" && typeof d?.sessionId === "string") {
			if ((getSessionConnection(d.sessionId) ?? null) !== d.connectionId) return;
			const id = terminalsStore.findBySessionId(d.sessionId);
			if (id) {
				void invoke("focus_main_window");
				navigateToTerminal(id);
			}
			return;
		}
		if (action === "open-runs") {
			void invoke("focus_main_window");
			automationsUi.openRuns({ connectionId: undefined });
			return;
		}
		if (action === "open-run" && typeof d?.id === "string") {
			void invoke("focus_main_window");
			automationsUi.openRun(d.id, { connectionId: undefined });
			return;
		}
		if (typeof d?.termId !== "string") return;
		const termId = d.termId;
		if (action === "navigate") {
			void invoke("focus_main_window");
			navigateToTerminal(termId);
		} else if (action === "promote") {
			globalWorkspaceStore.togglePromote(termId);
		}
	},
	Component: DetachedActivityDashboard,
};
