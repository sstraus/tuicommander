import { createMemo, createSignal, createUniqueId, For, Show } from "solid-js";
import { Button } from "../ui/Button";
import { GRAPH_NODE_HEIGHT, GRAPH_NODE_WIDTH, graphLayout, nodeTitle } from "./neutralGraph";
import type { NodeState, RunProgress } from "./neutralInspectionTypes";
import { stateWord } from "./RunList";
import s from "./WorkflowDesigner.module.css";

type Point = { x: number; y: number };
const midpoint = (a: Point, b: Point): Point => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });
const distance = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);
const point = (event: MouseEvent): Point => ({ x: event.clientX, y: event.clientY });

/** A pinned, read-only graph. Node states come from complete backend replay, not the event page. */
export function RunGraph(props: { progress: RunProgress }) {
	const definition = () => props.progress.publication.definition;
	const layout = createMemo(() => graphLayout(definition()));
	const marker = `run-arrow-${createUniqueId()}`;
	const [overview, setOverview] = createSignal(false);
	const [scale, setScale] = createSignal(1);
	const [panning, setPanning] = createSignal(false);
	const pointers = new Map<number, Point>();
	let viewport!: HTMLDivElement;
	let svg!: SVGSVGElement;

	function zoom(factor: number, from: Point, to = from) {
		const before = svg.getScreenCTM?.();
		const current = overview() && before ? before.a : scale();
		const next = Math.max(0.1, Math.min(4, current * factor));
		setOverview(false);
		setScale(next);
		const after = svg.getScreenCTM?.();
		if (!before || !after || !before.a || !before.d) return;
		viewport.scrollLeft += after.e + ((from.x - before.e) * after.a) / before.a - to.x;
		viewport.scrollTop += after.f + ((from.y - before.f) * after.d) / before.d - to.y;
	}

	function wheel(event: WheelEvent) {
		if (!event.deltaY) return;
		event.preventDefault();
		const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? viewport.clientHeight : 1;
		zoom(Math.exp(-event.deltaY * unit * 0.002), point(event));
	}

	function pointerDown(event: PointerEvent) {
		if (event.button !== 0 || pointers.size >= 2 || (pointers.size && event.pointerType !== "touch")) return;
		// Leave native scrollbar thumbs alone, including when they overlap the SVG.
		const bounds = viewport.getBoundingClientRect();
		const right = bounds.left + viewport.clientLeft + viewport.clientWidth;
		const bottom = bounds.top + viewport.clientTop + viewport.clientHeight;
		if (event.clientX >= right || event.clientY >= bottom) return;
		pointers.set(event.pointerId, point(event));
		viewport.setPointerCapture?.(event.pointerId);
		setPanning(true);
	}

	function pointerMove(event: PointerEvent) {
		const before = pointers.get(event.pointerId);
		if (!before) return;
		const after = point(event);
		pointers.set(event.pointerId, after);
		const other = [...pointers].find(([id]) => id !== event.pointerId)?.[1];
		if (other) {
			const previousDistance = distance(before, other);
			if (previousDistance > 0)
				zoom(distance(after, other) / previousDistance, midpoint(before, other), midpoint(after, other));
		} else {
			viewport.scrollLeft += before.x - after.x;
			viewport.scrollTop += before.y - after.y;
		}
	}

	function pointerEnd(event: PointerEvent) {
		pointers.delete(event.pointerId);
		setPanning(pointers.size > 0);
	}

	function toggleFit() {
		setScale(1);
		setOverview(!overview());
		viewport.scrollTop = 0;
		viewport.scrollLeft = 0;
	}
	const state = (id: string): NodeState | "unvisited" => props.progress.node_states[id] ?? "unvisited";
	return (
		<section aria-label="Pinned run graph" class={s.runGraph}>
			<For each={props.progress.resource_waits}>
				{(wait) => (
					<p role="status">
						Waiting on resource {wait.resource}, held by run {wait.owner_run}
					</p>
				)}
			</For>
			<div class={s.runGraphToolbar}>
				<Button size="compact" aria-pressed={overview()} onClick={toggleFit}>
					Fit to view
				</Button>
				<span class={s.muted}>
					{overview() ? "Overview" : `${Math.round(scale() * 100)}% · Drag to pan · Scroll or pinch to zoom`}
				</span>
			</div>
			<div
				ref={viewport}
				class={s.runGraphViewport}
				data-fit={overview()}
				data-panning={panning()}
				on:wheel={wheel}
				on:pointerdown={pointerDown}
				on:pointermove={pointerMove}
				on:pointerup={pointerEnd}
				on:pointercancel={pointerEnd}
				on:lostpointercapture={pointerEnd}
				role="region"
				aria-label="Scrollable run graph"
				tabindex="0"
			>
				<svg
					ref={svg}
					width={layout().width * scale()}
					height={layout().height * scale()}
					viewBox={`0 0 ${layout().width} ${layout().height}`}
					role="img"
					aria-label="Live run node states"
				>
					<defs>
						<marker id={marker} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto">
							<path d="M 0 0 L 10 5 L 0 10 z" fill="var(--fg-muted)" />
						</marker>
					</defs>
					<For each={Object.entries(definition().control.edges)}>
						{([from, routes]) => (
							<For each={Object.entries(routes)}>
								{([port, to]) => {
									const a = () => layout().positions[from];
									const b = () => layout().positions[to];
									return (
										<Show when={a() && b()}>
											<g class={s.runEdge} data-unvisited={state(from) === "unvisited" || state(to) === "unvisited"}>
												<path
													d={`M ${a().x + GRAPH_NODE_WIDTH / 2} ${a().y + GRAPH_NODE_HEIGHT} L ${b().x + GRAPH_NODE_WIDTH / 2} ${b().y}`}
													fill="none"
													stroke="currentColor"
													marker-end={`url(#${marker})`}
												/>
												{/* Keep decision labels legible against crossing lines. */}
												<text
													x={(a().x + b().x + GRAPH_NODE_WIDTH) / 2}
													y={(a().y + GRAPH_NODE_HEIGHT + b().y) / 2}
													text-anchor="middle"
													dominant-baseline="middle"
												>
													{port}
												</text>
											</g>
										</Show>
									);
								}}
							</For>
						)}
					</For>
					<For each={Object.keys(definition().control.nodes)}>
						{(id) => (
							<g
								class={s.runNode}
								data-state={state(id)}
								transform={`translate(${layout().positions[id].x},${layout().positions[id].y})`}
							>
								<title>
									{nodeTitle(id, definition(), props.progress.publication.editor.labels)} · {stateWord(state(id))}
								</title>
								<rect width={GRAPH_NODE_WIDTH} height={GRAPH_NODE_HEIGHT} rx="5" />
								<foreignObject x="10" y="0" width={GRAPH_NODE_WIDTH - 20} height={GRAPH_NODE_HEIGHT}>
									<div class={s.runNodeLabel}>
										<span>{nodeTitle(id, definition(), props.progress.publication.editor.labels)}</span>
										<small>{stateWord(state(id))}</small>
									</div>
								</foreignObject>
							</g>
						)}
					</For>
				</svg>
			</div>
		</section>
	);
}
