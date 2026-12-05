import { appLogger } from "../../stores/appLogger";
import type { BrowserFrame } from "./browserClient";
import { recordFrameTiming } from "./frameDecodeStats";

export interface FrameCanvas {
	/** Offer a frame. Only the newest frame is ever drawn. */
	push(frame: BrowserFrame): void;
	dispose(): void;
}

/**
 * Draws screencast frames onto a canvas, newest only.
 *
 * Decoding is asynchronous. Frames that arrive while one is decoding replace
 * each other in a single slot, and a frame that finished decoding after a newer
 * one arrived is dropped undrawn. `onDrawn(seq)` fires after each painted
 * frame and acknowledges every earlier seq too; a frame that fails to decode is
 * acknowledged as well, so a corrupt frame cannot stall the backend's window.
 */
export function createFrameCanvas(canvas: HTMLCanvasElement, onDrawn: (seq: number) => void): FrameCanvas {
	let latest: BrowserFrame | undefined;
	let busy = false;
	let disposed = false;

	async function pump(): Promise<void> {
		busy = true;
		try {
			while (latest && !disposed) {
				const frame = latest;
				latest = undefined;
				let bitmap: ImageBitmap;
				const t0 = performance.now();
				try {
					bitmap = await createImageBitmap(new Blob([frame.bytes as BlobPart], { type: "image/jpeg" }));
				} catch (err) {
					appLogger.warn("app", `browser: frame ${frame.seq} failed to decode`, err);
					onDrawn(frame.seq);
					continue;
				}
				if (disposed || latest) {
					bitmap.close();
					continue;
				}
				const t1 = performance.now();
				// Resizing clears the canvas. Do it only when a replacement is ready to paint.
				if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
				if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
				canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
				bitmap.close();
				recordFrameTiming(t1 - t0, performance.now() - t1);
				onDrawn(frame.seq);
			}
		} finally {
			busy = false;
		}
	}

	return {
		push(frame) {
			if (disposed) return;
			latest = frame;
			if (!busy) void pump();
		},
		dispose() {
			disposed = true;
			latest = undefined;
		},
	};
}
