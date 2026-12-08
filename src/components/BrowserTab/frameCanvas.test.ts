import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserFrame } from "./browserClient";
import { createFrameCanvas } from "./frameCanvas";

const frame = (seq: number): BrowserFrame => ({ seq, width: 100, height: 50, bytes: new Uint8Array([seq]) });

describe("createFrameCanvas", () => {
	const drawImage = vi.fn();
	let decodes: { resolve: (b: ImageBitmap) => void; reject: (e: unknown) => void }[];
	let closed: number;
	let canvas: HTMLCanvasElement;

	const bitmap = (width = 100, height = 50) => ({ width, height, close: () => closed++ }) as ImageBitmap;

	beforeEach(() => {
		decodes = [];
		closed = 0;
		drawImage.mockReset();
		canvas = document.createElement("canvas");
		vi.spyOn(canvas, "getContext").mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
		vi.stubGlobal(
			"createImageBitmap",
			vi.fn(() => new Promise<ImageBitmap>((resolve, reject) => decodes.push({ resolve, reject }))),
		);
	});
	afterEach(() => vi.unstubAllGlobals());

	it("draws only the newest frame when two more arrive during a decode", async () => {
		const drawn = vi.fn();
		const fc = createFrameCanvas(canvas, drawn);
		fc.push(frame(1));
		fc.push(frame(2));
		fc.push(frame(3));
		decodes[0].resolve(bitmap()); // frame 1 finishes after 2 and 3 arrived
		await vi.waitFor(() => expect(decodes).toHaveLength(2)); // only 3 is decoded next
		decodes[1].resolve(bitmap());
		await vi.waitFor(() => expect(drawn).toHaveBeenCalledTimes(1));
		expect(drawImage).toHaveBeenCalledTimes(1);
		expect(drawn).toHaveBeenCalledWith(3);
		expect(closed).toBe(2); // the stale bitmap is released undrawn
	});

	it("reports drawn(seq) after the frame is painted, never before", async () => {
		const drawn = vi.fn();
		createFrameCanvas(canvas, drawn).push(frame(7));
		expect(drawn).not.toHaveBeenCalled();
		decodes[0].resolve(bitmap());
		await vi.waitFor(() => expect(drawn).toHaveBeenCalledWith(7));
		expect(drawImage.mock.invocationCallOrder[0]).toBeLessThan(drawn.mock.invocationCallOrder[0]);
	});

	it("replaces the backing bitmap at the decoded size only when it can paint the new frame", async () => {
		canvas.width = 800;
		canvas.height = 600;
		const drawn = vi.fn();
		createFrameCanvas(canvas, drawn).push(frame(8));
		expect([canvas.width, canvas.height]).toEqual([800, 600]);
		decodes[0].resolve(bitmap(500, 400));
		await vi.waitFor(() => expect(drawn).toHaveBeenCalledWith(8));
		expect([canvas.width, canvas.height]).toEqual([500, 400]);
		expect(drawImage).toHaveBeenCalledWith(expect.anything(), 0, 0, 500, 400);
	});

	it("acknowledges a frame that fails to decode so the backend window cannot stall", async () => {
		const drawn = vi.fn();
		createFrameCanvas(canvas, drawn).push(frame(9));
		decodes[0].reject(new Error("bad jpeg"));
		await vi.waitFor(() => expect(drawn).toHaveBeenCalledWith(9));
		expect(drawImage).not.toHaveBeenCalled();
	});

	it("does not draw or acknowledge after dispose", async () => {
		const drawn = vi.fn();
		const fc = createFrameCanvas(canvas, drawn);
		fc.push(frame(1));
		fc.dispose();
		decodes[0].resolve(bitmap());
		await vi.waitFor(() => expect(closed).toBe(1));
		expect(drawImage).not.toHaveBeenCalled();
		expect(drawn).not.toHaveBeenCalled();
	});
});
