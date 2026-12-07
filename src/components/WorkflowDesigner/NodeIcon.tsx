import type { ControlNode } from "./neutralClient";

const PATHS: Record<ControlNode["type"], string> = {
	start: "M4 2.5v11l9-5.5z",
	end: "M3 3h10v10H3z",
	activity: "M2 3h12v10H2zm1.5 1.5v7h9v-7z",
	wait: "M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm.7 3v3.7l2.6 1.6-.7 1.2L7.3 8.5V4z",
	condition: "M8 1l7 7-7 7-7-7zm0 2.1L3.1 8 8 12.9 12.9 8z",
	fork: "M7.3 1h1.4v4.3l4 4V15h-1.4V9.9L8 6.6 4.7 9.9V15H3.3V9.3l4-4z",
	collection: "M2 3h12v1.5H2zm0 4.2h12v1.5H2zm0 4.3h12V13H2z",
	loop: "M8 2.5a5.5 5.5 0 1 0 5.3 7h-1.5A4 4 0 1 1 8 4c1 0 2 .4 2.7 1L9 6.8h5V1.8l-2.2 2.1A5.5 5.5 0 0 0 8 2.5z",
};

/** Monochrome glyph for a control node type. */
export function NodeIcon(props: { type: ControlNode["type"] }) {
	return (
		<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
			<path d={PATHS[props.type]} />
		</svg>
	);
}
