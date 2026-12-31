import { afterEach, beforeEach, describe, expect, it } from "vitest";
import "../mocks/tauri";
import { terminalsStore } from "../../stores/terminals";

describe("terminalsStore - lastDataAt", () => {
	beforeEach(() => {
		for (const id of terminalsStore.getIds()) {
			terminalsStore.remove(id);
		}
	});

	afterEach(() => {
		terminalsStore._testCancelPendingTimers();
	});

	it("new terminals have lastDataAt set to null", () => {
		const id = terminalsStore.add({
			sessionId: null,
			fontSize: 14,
			name: "Test",
			cwd: null,
			awaitingInput: null,
		});
		expect(terminalsStore.get(id)?.lastDataAt).toBeNull();
	});

	it("lastDataAt can be updated via update()", () => {
		const id = terminalsStore.add({
			sessionId: null,
			fontSize: 14,
			name: "Test",
			cwd: null,
			awaitingInput: null,
		});
		const now = Date.now();
		terminalsStore.update(id, { lastDataAt: now });
		expect(terminalsStore.get(id)?.lastDataAt).toBe(now);
	});

	it("touchLastDataAt does not write to the store before a flush", () => {
		const id = terminalsStore.add({
			sessionId: null,
			fontSize: 14,
			name: "Test",
			cwd: null,
			awaitingInput: null,
		});
		const now = Date.now();
		terminalsStore.touchLastDataAt(id, now);
		expect(terminalsStore.get(id)?.lastDataAt).toBeNull();
	});

	it("flushLastDataAt syncs non-reactive map to store", () => {
		const id = terminalsStore.add({
			sessionId: null,
			fontSize: 14,
			name: "Test",
			cwd: null,
			awaitingInput: null,
		});
		const now = Date.now();
		terminalsStore.touchLastDataAt(id, now);
		terminalsStore.flushLastDataAt();
		expect(terminalsStore.get(id)?.lastDataAt).toBe(now);
	});
});
