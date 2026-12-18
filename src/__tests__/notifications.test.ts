import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Mock the invoke module — NotificationManager delegates to Rust
vi.mock("../invoke", () => ({
	invoke: vi.fn().mockResolvedValue(undefined),
}));

describe("NotificationManager", () => {
	let NotificationManager: typeof import("../notifications").NotificationManager;
	let manager: InstanceType<typeof NotificationManager>;
	let mockInvoke: ReturnType<typeof vi.fn>;

	beforeEach(async () => {
		vi.useFakeTimers();
		vi.advanceTimersByTime(1000);
		vi.resetModules();

		const mod = await import("../notifications");
		NotificationManager = mod.NotificationManager;
		manager = new NotificationManager();

		const invokeModule = await import("../invoke");
		mockInvoke = invokeModule.invoke as ReturnType<typeof vi.fn>;
		mockInvoke.mockClear();
	});

	afterEach(() => {
		vi.useRealTimers();
	});

	describe("constructor", () => {
		it("uses defaults", () => {
			const config = manager.getConfig();
			expect(config.enabled).toBe(true);
			expect(config.volume).toBe(0.5);
		});

		it("merges partial config", () => {
			const m = new NotificationManager({ volume: 0.8 });
			expect(m.getConfig().volume).toBe(0.8);
			expect(m.getConfig().enabled).toBe(true);
		});
	});

	describe("play()", () => {
		it("calls Rust play_notification_sound when enabled", async () => {
			await manager.play("question");
			expect(mockInvoke).toHaveBeenCalledWith("play_notification_sound", {
				sound: "question",
				volume: 0.5,
				device: null,
				file: null,
			});
		});

		it("does nothing when disabled", async () => {
			manager.setEnabled(false);
			await manager.play("question");
			expect(mockInvoke).not.toHaveBeenCalled();
		});

		it("does nothing when specific sound is disabled", async () => {
			manager.setSoundEnabled("question", false);
			await manager.play("question");
			expect(mockInvoke).not.toHaveBeenCalled();
		});

		it("rate-limits rapid plays of the same sound", async () => {
			await manager.play("question");
			await manager.play("question");
			// Only first call should go through
			expect(mockInvoke).toHaveBeenCalledTimes(1);
		});

		it("rate-limits rapid plays across different sounds so native audio cannot overlap", async () => {
			await manager.play("completion");
			await manager.play("question");
			await manager.play("attention");

			expect(mockInvoke).toHaveBeenCalledTimes(1);
			expect(mockInvoke).toHaveBeenCalledWith("play_notification_sound", {
				sound: "completion",
				volume: 0.5,
				device: null,
				file: null,
			});
		});

		it("allows play after rate limit interval", async () => {
			await manager.play("question");
			expect(mockInvoke).toHaveBeenCalledTimes(1);
			// Advance past the 500ms rate limit
			await vi.advanceTimersByTimeAsync(600);
			await manager.play("completion");
			expect(mockInvoke).toHaveBeenCalledTimes(2);
		});

		it("force bypasses the rate limit (rapid A/B test clicks all play)", async () => {
			await manager.play("question", { force: true });
			await manager.play("question", { force: true });
			expect(mockInvoke).toHaveBeenCalledTimes(2);
		});

		it("force plays even when notifications are disabled", async () => {
			manager.setEnabled(false);
			await manager.play("question", { force: true });
			expect(mockInvoke).toHaveBeenCalledTimes(1);
		});

		it("force plays even when the specific sound is disabled", async () => {
			manager.setSoundEnabled("question", false);
			await manager.play("question", { force: true });
			expect(mockInvoke).toHaveBeenCalledTimes(1);
		});

		it("force uses the current volume", async () => {
			manager.setVolume(0.8);
			await manager.play("completion", { force: true });
			expect(mockInvoke).toHaveBeenCalledWith("play_notification_sound", {
				sound: "completion",
				volume: 0.8,
				device: null,
				file: null,
			});
		});

		it("handles invoke error gracefully", async () => {
			mockInvoke.mockRejectedValueOnce(new Error("audio error"));
			// Should not throw
			await expect(manager.play("question")).resolves.toBeUndefined();
		});

		it("sends the sound file configured for that type", async () => {
			manager.updateConfig({ sound_files: { question: "/sounds/question.ogg" } });
			await manager.play("question");
			await vi.advanceTimersByTimeAsync(600);
			await manager.play("completion");
			expect(mockInvoke).toHaveBeenNthCalledWith(1, "play_notification_sound", {
				sound: "question",
				volume: 0.5,
				device: null,
				file: "/sounds/question.ogg",
			});
			// Types without a file keep the built-in tone.
			expect(mockInvoke).toHaveBeenNthCalledWith(2, "play_notification_sound", {
				sound: "completion",
				volume: 0.5,
				device: null,
				file: null,
			});
		});

		// Catches: the Settings Test button previewing a different sound, volume or
		// device than the notification the user will actually hear.
		it("Test button and real notification send the same request", async () => {
			manager.updateConfig({
				volume: 0.7,
				audio_device: "Desk Speakers",
				sound_files: { attention: "/sounds/call.wav" },
			});
			await manager.play("attention", { force: true });
			await vi.advanceTimersByTimeAsync(600);
			await manager.play("attention");
			expect(mockInvoke).toHaveBeenCalledTimes(2);
			expect(mockInvoke.mock.calls[0]).toEqual(mockInvoke.mock.calls[1]);
			expect(mockInvoke.mock.calls[0][1]).toEqual({
				sound: "attention",
				volume: 0.7,
				device: "Desk Speakers",
				file: "/sounds/call.wav",
			});
		});

		it("a cleared sound file plays the built-in tone again", async () => {
			manager.updateConfig({ sound_files: { info: "/sounds/info.wav" } });
			manager.updateConfig({ sound_files: { info: null } });
			await manager.play("info");
			expect(mockInvoke).toHaveBeenCalledWith("play_notification_sound", {
				sound: "info",
				volume: 0.5,
				device: null,
				file: null,
			});
		});

		it("passes configured volume to Rust", async () => {
			manager.setVolume(0.8);
			await manager.play("completion");
			expect(mockInvoke).toHaveBeenCalledWith("play_notification_sound", {
				sound: "completion",
				volume: 0.8,
				device: null,
				file: null,
			});
		});
	});

	describe("convenience play methods", () => {
		it("playQuestion delegates to play", async () => {
			const spy = vi.spyOn(manager, "play").mockResolvedValue(undefined);
			await manager.playQuestion();
			expect(spy).toHaveBeenCalledWith("question");
		});

		it("playError delegates to play", async () => {
			const spy = vi.spyOn(manager, "play").mockResolvedValue(undefined);
			await manager.playError();
			expect(spy).toHaveBeenCalledWith("error");
		});

		it("playCompletion delegates to play", async () => {
			const spy = vi.spyOn(manager, "play").mockResolvedValue(undefined);
			await manager.playCompletion();
			expect(spy).toHaveBeenCalledWith("completion");
		});

		it("playWarning delegates to play", async () => {
			const spy = vi.spyOn(manager, "play").mockResolvedValue(undefined);
			await manager.playWarning();
			expect(spy).toHaveBeenCalledWith("warning");
		});

		it("playInfo delegates to play", async () => {
			const spy = vi.spyOn(manager, "play").mockResolvedValue(undefined);
			await manager.playInfo();
			expect(spy).toHaveBeenCalledWith("info");
		});
	});

	describe("configuration methods", () => {
		it("setEnabled updates enabled state", () => {
			manager.setEnabled(false);
			expect(manager.getConfig().enabled).toBe(false);
		});

		it("setVolume clamps to 0-1", () => {
			manager.setVolume(1.5);
			expect(manager.getConfig().volume).toBe(1);
			manager.setVolume(-0.5);
			expect(manager.getConfig().volume).toBe(0);
		});

		it("setSoundEnabled updates specific sound and leaves the others on", () => {
			manager.setSoundEnabled("question", false);
			expect(manager.getConfig().sounds.question).toBe(false);
			expect(manager.getConfig().sounds.warning).toBe(true);
		});

		it("getConfig returns a copy, so callers cannot mutate the live config", () => {
			const config = manager.getConfig();
			config.volume = 0.99;
			expect(manager.getConfig().volume).toBe(0.5);
		});

		it("updateConfig merges config", () => {
			manager.updateConfig({ volume: 0.9, enabled: false });
			expect(manager.getConfig().volume).toBe(0.9);
			expect(manager.getConfig().enabled).toBe(false);
		});
	});

	describe("isAvailable()", () => {
		it("always returns true (native audio via Rust)", () => {
			expect(manager.isAvailable()).toBe(true);
		});
	});
});

describe("DEFAULT_NOTIFICATION_CONFIG", () => {
	it("has expected defaults", async () => {
		vi.resetModules();
		const mod = await import("../notifications");
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.enabled).toBe(true);
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.volume).toBe(0.5);
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.sounds.question).toBe(true);
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.sounds.error).toBe(true);
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.sounds.completion).toBe(true);
		expect(mod.DEFAULT_NOTIFICATION_CONFIG.sounds.warning).toBe(true);
	});
});

describe("browser attention sound", () => {
	const originalTauriInternals = (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
	const originalTauriShim = (globalThis as Record<string, unknown>).__TAURI_SHIM__;

	afterEach(() => {
		(globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = originalTauriInternals;
		if (originalTauriShim === undefined) {
			delete (globalThis as Record<string, unknown>).__TAURI_SHIM__;
		} else {
			(globalThis as Record<string, unknown>).__TAURI_SHIM__ = originalTauriShim;
		}
		vi.unstubAllGlobals();
	});

	it("schedules the approved G4-G4-E5 double-knock motif", async () => {
		(globalThis as Record<string, unknown>).__TAURI_SHIM__ = true;
		const oscillators = Array.from({ length: 3 }, () => ({
			type: "sine" as OscillatorType,
			frequency: { value: 0 },
			connect: vi.fn(),
			disconnect: vi.fn(),
			start: vi.fn(),
			stop: vi.fn(),
			onended: null as (() => void) | null,
		}));
		let oscillatorIndex = 0;
		vi.stubGlobal(
			"AudioContext",
			class {
				currentTime = 10;
				state = "running";
				destination = {};
				resume = vi.fn();
				createGain = () => ({ gain: { value: 0 }, connect: vi.fn() });
				createOscillator = () => oscillators[oscillatorIndex++];
			},
		);
		vi.resetModules();

		const { NotificationManager } = await import("../notifications");
		await new NotificationManager().play("attention");

		const starts = oscillators.map((oscillator) => oscillator.start.mock.calls[0][0]);
		const stops = oscillators.map((oscillator) => oscillator.stop.mock.calls[0][0]);
		expect(starts.map((time) => Math.round((time - 10) * 1000))).toEqual([0, 125, 250]);
		expect(stops.map((time) => Math.round((time - 10) * 1000))).toEqual([75, 200, 390]);
		expect(starts.slice(1).map((time, index) => Math.round((time - stops[index]) * 1000))).toEqual([50, 50]);
		expect(oscillators.map((oscillator) => oscillator.frequency.value)).toEqual([392, 392, 659]);
		expect(oscillators.map((oscillator) => oscillator.type)).toEqual(["triangle", "triangle", "triangle"]);
	});
});
