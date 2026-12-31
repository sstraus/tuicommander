import { hiddenMarkerRows, type OverlayBlock, planSuggestOverlay, promptEnd, type RowSnapshot } from "./suggestOverlay";

export interface MarkerPlan {
	hidden: ReadonlySet<number>;
	answerMarkers: ReadonlySet<number>;
	key: string;
	blocks: OverlayBlock[];
	/** Offscreen prompt whose missing prefix must be read before classifying this viewport. */
	pendingPrompt?: number;
	promptBoundary?: PromptBoundary;
}

export interface PromptBoundary {
	end: number;
	/** False when the read ended while still inside the prompt. */
	resolved: boolean;
}

/** Ordinary marker continuation lookback; prompt ownership is independent of this bound. */
export const MARKER_LOOKBACK_ROWS = 128;
/** Older prompt anchors need independently cached ownership, even within lookback. */
const PROMPT_INLINE_ROWS = 32;
/** Maximum synchronous ownership prefix and rows fetched by one background read. */
export const MARKER_PREFIX_BUDGET = 128;

export function markerPromptStart(promptRows: readonly number[], base = 0): number | undefined {
	let latest: number | undefined;
	for (const row of promptRows)
		if (row < base - PROMPT_INLINE_ROWS && (latest === undefined || row > latest)) latest = row;
	return latest;
}

/** Shared by live-frame and cached smooth-scroll painting; includes the bottom overscan row. */
export function planCanvasMarkers(
	rows: number,
	getRow: (i: number) => RowSnapshot | null,
	promptRows: readonly number[] = [],
	boundary?: PromptBoundary,
): MarkerPlan {
	let firstRow = -MARKER_LOOKBACK_ROWS;
	const start = markerPromptStart(promptRows);
	let promptBoundary: PromptBoundary | undefined;
	if (start !== undefined) {
		if (boundary && !boundary.resolved && boundary.end < rows + 1)
			return { hidden: new Set(), answerMarkers: new Set(), key: "", blocks: [], pendingPrompt: start };
		let end = boundary?.end;
		if (end === undefined) {
			let missing = !getRow(start);
			const limit = Math.min(rows + 1, start + MARKER_PREFIX_BUDGET);
			end = promptEnd(start, limit, (i) => {
				const row = getRow(i);
				if (!row) missing = true;
				return row;
			});
			// A cache miss is not evidence that the prompt ended. Fetch its prefix
			// rather than guessing from the indentation of the visible marker.
			if (missing || (end === limit && limit < rows + 1))
				return { hidden: new Set(), answerMarkers: new Set(), key: "", blocks: [], pendingPrompt: start };
		}
		promptBoundary = { end, resolved: boundary?.resolved ?? end < rows + 1 };
		firstRow = Math.max(firstRow, end);
	}
	const plan = planSuggestOverlay(rows + 1, getRow, firstRow);
	return {
		promptBoundary,
		hidden: hiddenMarkerRows(plan.blocks),
		answerMarkers: plan.answerMarkers,
		key: plan.key,
		blocks: plan.blocks,
	};
}

/** Read only until output starts, not the rest of a potentially long-running turn. */
export async function readMarkerPromptBoundary(
	start: number,
	end: number,
	readRows: (start: number, end: number) => Promise<RowSnapshot[] | null>,
	budget = Number.POSITIVE_INFINITY,
): Promise<PromptBoundary | null> {
	const stop = Math.min(end, start + budget);
	for (let from = start; from < stop; from += 256) {
		// Include the previous row so the wire wrap flag at a chunk boundary is preserved.
		const overlap = from > start ? 1 : 0;
		const chunk = await readRows(from - overlap, Math.min(from + 256, stop));
		if (!chunk) return null;
		// The preceding row supplies blank separation; only the new rows are classified.
		const next = promptEnd(0, chunk.length, (i) => chunk[i] ?? null);
		if (next < chunk.length) return { end: from - overlap + next, resolved: true };
	}
	return { end: stop, resolved: false };
}

/**
 * What a landed prompt-boundary read does. `raced`: history was committed while it
 * was in flight, so its rows are stale. A raced read is retried by the next marker
 * plan; it must not force a repaint, or a streaming turn repaints the whole grid at
 * IPC rate. Only a stored boundary that covers the viewport (`needEnd`) can change
 * the plan, so only that repaints.
 */
export function markerPromptReadAction(
	result: PromptBoundary | null,
	raced: boolean,
	needEnd: number,
): "drop" | "retry" | "continue" | "repaint" {
	if (!result) return "drop";
	if (raced) return "retry";
	if (!result.resolved && result.end < needEnd) return "continue";
	return "repaint";
}

/** Where a plan's viewport-relative rows sit: the absolute top row and the row-cache generation. */
export interface MarkerPlanAnchor {
	base: number;
	generation: number;
}

/** Only recent resolved output is retained, and only for pending ownership reads. */
const RETAINED_MARKER_ROWS_MAX = 512;

interface RetainedMarkerRow {
	snapshot: RowSnapshot;
	hidden: boolean;
	answerMarker: boolean;
	blocks: OverlayBlock[];
}

function sameMarkerSnapshot(a: RowSnapshot | null, b: RowSnapshot | null): boolean {
	return a === b || (!!a && !!b && a.text === b.text && a.isWrapped === b.isWrapped);
}

/**
 * One planner for both paint paths. Whole-row movement replans the visible band;
 * sub-row pixel movement with unchanged inputs returns the same plan. Context is
 * always read from the current source, never from retained classification text.
 *
 * While prompt ownership is pending, only each unchanged row's last resolved
 * classification is reused. A streaming tail cannot erase an unchanged marker.
 */
export function createCanvasMarkerPlanner(): (
	rows: number,
	getRow: (i: number) => RowSnapshot | null,
	prompts?: readonly number[],
	boundary?: PromptBoundary,
	anchor?: MarkerPlanAnchor,
) => MarkerPlan {
	const retained = new Map<number, RetainedMarkerRow>();
	let generation: number | undefined;
	let previous:
		| {
				base: number;
				rows: number;
				promptKey: string;
				boundaryEnd?: number;
				boundaryResolved?: boolean;
				inputs: ReadonlyMap<number, RowSnapshot | null>;
				plan: MarkerPlan;
		  }
		| undefined;
	return (rows, getRow, prompts = [], boundary, anchor = { base: 0, generation: 0 }) => {
		const { base } = anchor;
		if (generation !== anchor.generation) {
			retained.clear();
			previous = undefined;
			generation = anchor.generation;
		}
		const current = new Map<number, RowSnapshot | null>();
		const read = (index: number): RowSnapshot | null => {
			if (!current.has(index)) current.set(index, getRow(index));
			return current.get(index)!;
		};
		const inputs = new Map<number, RowSnapshot | null>();
		// Pending plans may stop at the missing prefix; their own output rows still
		// participate in memo invalidation and row-local fallback validation.
		for (let index = -1; index <= rows; index++) inputs.set(index, read(index));
		const promptKey = prompts.join(",");
		if (
			previous &&
			previous.base === base &&
			previous.rows === rows &&
			previous.promptKey === promptKey &&
			previous.boundaryEnd === boundary?.end &&
			previous.boundaryResolved === boundary?.resolved &&
			[...previous.inputs].every(([index, snapshot]) => sameMarkerSnapshot(read(index), snapshot))
		)
			return previous.plan;

		const fresh = planCanvasMarkers(
			rows,
			(index) => {
				const snapshot = read(index);
				inputs.set(index, snapshot);
				return snapshot;
			},
			prompts,
			boundary,
		);
		const hidden = new Set<number>();
		const answerMarkers = new Set<number>();
		const blocks: OverlayBlock[] = [];
		for (let index = -1; index <= rows; index++) {
			const absolute = base + index;
			const snapshot = read(index);
			if (!snapshot) continue;
			let value = retained.get(absolute);
			if (fresh.pendingPrompt === undefined) {
				value = {
					snapshot,
					hidden: fresh.hidden.has(index),
					answerMarker: fresh.answerMarkers.has(index),
					blocks: fresh.blocks.filter((block) => block.row === index).map((block) => ({ ...block, row: absolute })),
				};
				retained.delete(absolute);
				retained.set(absolute, value);
			} else if (!value || !sameMarkerSnapshot(value.snapshot, snapshot)) {
				retained.delete(absolute);
				continue;
			}
			if (value.hidden) hidden.add(index);
			if (value.answerMarker) answerMarkers.add(index);
			if (index < rows) blocks.push(...value.blocks.map((block) => ({ ...block, row: index })));
		}
		const limit = Math.max(RETAINED_MARKER_ROWS_MAX, rows + 2);
		while (retained.size > limit) retained.delete(retained.keys().next().value!);
		const plan: MarkerPlan = {
			hidden,
			answerMarkers,
			blocks,
			key:
				hidden.size || answerMarkers.size || blocks.length
					? JSON.stringify([[...hidden], [...answerMarkers], blocks])
					: "",
			pendingPrompt: fresh.pendingPrompt,
			promptBoundary: fresh.promptBoundary,
		};
		previous = {
			base,
			rows,
			promptKey,
			boundaryEnd: boundary?.end,
			boundaryResolved: boundary?.resolved,
			inputs,
			plan,
		};
		return plan;
	};
}

/** Cache text and wrap interpretation separately; the preceding row may change alone. */
export function cachedMarkerSnapshot<T extends object>(
	read: (row: T) => string,
	endColumn?: (row: T, offset: number) => number,
): (row: T, wrapped: boolean) => RowSnapshot {
	const snapshots = new WeakMap<T, RowSnapshot>();
	return (row, wrapped) => {
		let snapshot = snapshots.get(row);
		if (!snapshot || snapshot.isWrapped !== wrapped) {
			snapshot = { text: snapshot?.text ?? read(row), isWrapped: wrapped };
			if (endColumn) snapshot.endColumn = (offset) => endColumn(row, offset);
			snapshots.set(row, snapshot);
		}
		return snapshot;
	};
}
