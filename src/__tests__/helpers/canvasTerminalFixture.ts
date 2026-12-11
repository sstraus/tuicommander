import { vi } from "vitest";
import { VisibleIntersectionObserver } from "./visibleIntersectionObserver";

/** Browser plumbing shared by mounted terminal tests; protocol and paint oracles stay local. */
export function installCanvasTerminalFixture(
	options: {
		cellWidth?: number;
		observers?: false;
		box?: { width: number; height: number };
		loadFont?: () => Promise<unknown[]>;
	} = {},
): void {
	Object.defineProperty(document, "fonts", {
		configurable: true,
		value: { load: options.loadFont ?? (async () => []), ready: Promise.resolve() },
	});
	if (options.observers !== false) {
		vi.stubGlobal(
			"ResizeObserver",
			class {
				observe() {}
				disconnect() {}
			},
		);
		vi.stubGlobal("IntersectionObserver", VisibleIntersectionObserver);
	}

	if (options.cellWidth !== undefined) {
		vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
			new Proxy(
				{},
				{
					get: (_target, key) =>
						key === "measureText"
							? () => ({ width: options.cellWidth, fontBoundingBoxAscent: 10, fontBoundingBoxDescent: 3 })
							: vi.fn(),
				},
			) as unknown as CanvasRenderingContext2D,
		);
	}
	if (options.box) {
		const { width, height } = options.box;
		vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
			width,
			height,
			top: 0,
			left: 0,
			right: width,
			bottom: height,
			x: 0,
			y: 0,
			toJSON: () => ({}),
		});
	}
}
