import { beforeEach, describe, expect, it, vi } from "vitest";
import { useDictation } from "../../hooks/useDictation";
import { dictationStore } from "../../stores/dictation";
import { popModal, pushModal } from "../../stores/modalStack";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { mockInvoke } from "../mocks/tauri";

/** Set auto-send for real. `setAutoSend` goes through a load-modify-save that
 * refuses to save when the stored config cannot be read, so it needs the
 * stored config to exist. */
async function setAutoSend(value: boolean) {
	mockInvoke.mockResolvedValueOnce({}).mockResolvedValueOnce(undefined);
	await dictationStore.saveConfig({ auto_send: value });
	expect(dictationStore.state.autoSend).toBe(value);
}

function resetStores() {
	for (const id of terminalsStore.getIds()) {
		terminalsStore.remove(id);
	}
}

/** Helper to create a successful TranscribeResponse */
function transcribeOk(text: string, truncatedS = 0) {
	return { text, skip_reason: null, duration_s: 1.5, truncated_s: truncatedS };
}

/** Helper to create a skipped TranscribeResponse */
function transcribeSkipped(reason: string) {
	return { text: "", skip_reason: reason, duration_s: 0.3, truncated_s: 0 };
}

describe("useDictation", () => {
	const mockPty = {
		write: vi.fn().mockResolvedValue(undefined),
	};

	const mockDictationStore = {
		state: {
			enabled: true,
			recording: false,
			processing: false,
			loading: false,
			modelStatus: "ready" as "not_downloaded" | "downloaded" | "ready",
			handsFree: null as { armed: boolean } | null,
		},
		refreshStatus: vi.fn().mockResolvedValue(undefined),
		startRecording: vi.fn().mockResolvedValue(undefined),
		stopRecording: vi.fn().mockResolvedValue(transcribeOk("hello world")),
		refreshHandsFree: vi.fn().mockResolvedValue(undefined),
		disarmHandsFree: vi.fn().mockResolvedValue(undefined),
	};

	const mockSetStatusInfo = vi.fn();
	const mockOpenSettings = vi.fn();

	let dictation: ReturnType<typeof useDictation>;

	beforeEach(async () => {
		// The Messages bell persists through a debounced timer that outlives the test.
		vi.spyOn(toastsStore, "addToBell").mockReturnValue(-1);
		resetStores();
		vi.clearAllMocks();

		// Auto-send defaults on; the plain-insertion tests below need it off.
		await setAutoSend(false);

		// Reset mock state
		mockDictationStore.state = {
			enabled: true,
			recording: false,
			processing: false,
			loading: false,
			modelStatus: "ready",
			handsFree: null,
		};

		// Default: startRecording sets recording=true (mimics real store behavior)
		mockDictationStore.startRecording.mockImplementation(async () => {
			mockDictationStore.state.recording = true;
		});

		// Default: stopRecording returns success
		mockDictationStore.stopRecording.mockResolvedValue(transcribeOk("hello world"));

		dictation = useDictation({
			pty: mockPty,
			dictation: mockDictationStore,
			setStatusInfo: mockSetStatusInfo,
			openSettings: mockOpenSettings,
		});
	});

	describe("handleDictationStart", () => {
		// Catches: a refused overlapping mic/hotkey start makes release skip the active recording.
		it("stops and delivers the original recording after a second start is refused", async () => {
			const input = document.createElement("textarea");
			document.body.appendChild(input);
			input.focus();
			mockDictationStore.stopRecording.mockImplementationOnce(async () => {
				mockDictationStore.state.recording = false;
				return transcribeOk("hello world");
			});
			try {
				await dictation.handleDictationStart("fn");
				await dictation.handleDictationStart("hotkey");
				await dictation.handleDictationStop();
				expect(mockDictationStore.state.recording).toBe(false);
				expect(input.value).toBe("hello world");
			} finally {
				input.remove();
			}
		});

		// Catches: a dialog opens by itself, the user dictates the answer, and the terminal behind it
		// gets the text and Enter. The hotkey must still stop hands-free and a running recording.
		it("does not record for the terminal behind an open dialog", async () => {
			await setAutoSend(true);
			terminalsStore.setActive(
				terminalsStore.add({ sessionId: "s1", fontSize: 14, name: "Test", cwd: null, awaitingInput: null }),
			);
			const dialog = document.body.appendChild(document.createElement("div"));
			dialog.innerHTML = "<button>Later</button><textarea></textarea>";
			const shown = () => mockSetStatusInfo.mock.lastCall?.[0];
			let modal = 0;
			const openDialog = () => {
				modal = pushModal(undefined, () => dialog);
				dialog.querySelector("button")?.focus();
			};
			try {
				openDialog();
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();
				expect(mockDictationStore.state.recording).toBe(false);
				expect(mockPty.write.mock.calls).toEqual([]);
				expect(shown()).toBe("Dictation: close the dialog, or click a text field in it");

				mockDictationStore.state.handsFree = { armed: true };
				await dictation.handleDictationStart();
				expect(shown()).toBe("Hands-free: stopped");
				mockDictationStore.state.handsFree = null;

				const field = dialog.querySelector("textarea")!;
				field.focus();
				await dictation.handleDictationStart();
				dialog.querySelector("button")?.focus();
				mockDictationStore.stopRecording.mockImplementationOnce(async () => {
					mockDictationStore.state.recording = false;
					return transcribeOk("the main branch");
				});
				await dictation.handleDictationStop();
				expect(mockDictationStore.state.recording).toBe(false);
				expect(field.value).toBe("the main branch");
			} finally {
				popModal(modal);
				dialog.remove();
			}
		});

		it("starts recording when enabled and ready", async () => {
			await dictation.handleDictationStart("fn");

			expect(mockDictationStore.refreshStatus).toHaveBeenCalled();
			expect(mockDictationStore.startRecording).toHaveBeenCalledWith("fn");
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: recording…");
		});

		it("does nothing when disabled", async () => {
			mockDictationStore.state.enabled = false;

			await dictation.handleDictationStart();

			expect(mockDictationStore.refreshStatus).not.toHaveBeenCalled();
			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
		});

		// Criterion 2: the hotkey is the stop control for a conversation, not a
		// second microphone opened on top of the one hands-free already holds.
		it("stops a running hands-free conversation instead of recording", async () => {
			mockDictationStore.refreshHandsFree.mockImplementation(async () => {
				mockDictationStore.state.handsFree = { armed: true };
			});

			await dictation.handleDictationStart();

			expect(mockDictationStore.disarmHandsFree).toHaveBeenCalled();
			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Hands-free: stopped");
		});

		// The mode ends by itself when its terminal closes. Trusting the stored
		// flag would eat the keypress that was meant to start a recording.
		it("re-reads hands-free state rather than trusting a stale armed flag", async () => {
			mockDictationStore.state.handsFree = { armed: true };
			mockDictationStore.refreshHandsFree.mockImplementation(async () => {
				mockDictationStore.state.handsFree = { armed: false };
			});

			await dictation.handleDictationStart();

			expect(mockDictationStore.disarmHandsFree).not.toHaveBeenCalled();
			expect(mockDictationStore.startRecording).toHaveBeenCalled();
		});

		it("does nothing when already recording", async () => {
			mockDictationStore.state.recording = true;

			await dictation.handleDictationStart();

			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
		});

		it("does nothing when processing", async () => {
			mockDictationStore.state.processing = true;

			await dictation.handleDictationStart();

			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
		});

		it("does nothing when loading", async () => {
			mockDictationStore.state.loading = true;

			await dictation.handleDictationStart();

			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
		});

		it("opens settings when model not downloaded", async () => {
			mockDictationStore.state.modelStatus = "not_downloaded";

			await dictation.handleDictationStart();

			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: model not downloaded — open Settings > Voice");
			expect(mockOpenSettings).toHaveBeenCalledWith("dictation");
			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
		});

		it("shows loading message when model not ready", async () => {
			mockDictationStore.state.modelStatus = "downloaded";

			await dictation.handleDictationStart();

			expect(mockSetStatusInfo).toHaveBeenCalledWith(
				"Dictation: loading model into memory (first use takes a moment)…",
			);
			expect(mockDictationStore.startRecording).toHaveBeenCalled();
		});

		it("sets error status when start fails", async () => {
			mockDictationStore.startRecording.mockRejectedValueOnce(new Error("mic denied"));

			await dictation.handleDictationStart();

			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: failed to start recording");
		});

		it("blocks when Rust reports still processing after refresh", async () => {
			// refreshStatus updates state to show Rust is still processing
			mockDictationStore.refreshStatus.mockImplementationOnce(async () => {
				mockDictationStore.state.processing = true;
			});

			await dictation.handleDictationStart();

			expect(mockDictationStore.startRecording).not.toHaveBeenCalled();
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: previous session still active");
		});
	});

	describe("handleDictationStop", () => {
		it("transcribes and writes to active terminal", async () => {
			const id = terminalsStore.add({
				sessionId: "sess-1",
				fontSize: 14,
				name: "Test",
				cwd: null,
				awaitingInput: null,
			});
			terminalsStore.setActive(id);

			// Full push-to-talk cycle: start then stop
			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: transcribing…");
			expect(mockDictationStore.stopRecording).toHaveBeenCalled();
			expect(mockPty.write).toHaveBeenCalledWith("sess-1", "hello world");
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Ready");
		});

		it("says the recording was truncated instead of reporting plain success", async () => {
			const id = terminalsStore.add({
				sessionId: "sess-trunc",
				fontSize: 14,
				name: "Test",
				cwd: null,
				awaitingInput: null,
			});
			terminalsStore.setActive(id);
			mockDictationStore.stopRecording.mockResolvedValueOnce(transcribeOk("tail of a long recording", 42.4));

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			// The text still lands — it is the part that was transcribed.
			expect(mockPty.write).toHaveBeenCalledWith("sess-trunc", "tail of a long recording");
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: 42s of audio were lost before transcription");
			expect(mockSetStatusInfo).not.toHaveBeenCalledWith("Ready");
		});

		it("does nothing when not recording and no pending start", async () => {
			mockDictationStore.state.recording = false;

			await dictation.handleDictationStop();

			expect(mockDictationStore.stopRecording).not.toHaveBeenCalled();
		});

		it("sets status when no active terminal", async () => {
			// Start then stop with no terminal active
			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: no active terminal");
		});

		it("shows skip reason when transcription is skipped", async () => {
			mockDictationStore.stopRecording.mockResolvedValueOnce(transcribeSkipped("too short (0.3s, need 0.5s)"));

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			expect(mockPty.write).not.toHaveBeenCalled();
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: too short (0.3s, need 0.5s)");
		});

		it("shows no-text message when text is empty without skip_reason", async () => {
			mockDictationStore.stopRecording.mockResolvedValueOnce(transcribeOk("   "));

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			expect(mockPty.write).not.toHaveBeenCalled();
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: no text recognized");
		});

		it("shows failure message when stopRecording returns null", async () => {
			mockDictationStore.stopRecording.mockResolvedValueOnce(null);

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			expect(mockPty.write).not.toHaveBeenCalled();
			expect(mockSetStatusInfo).toHaveBeenCalledWith("Dictation: transcription failed");
		});

		it("routes to PTY when focus is on an input inside [data-terminal-container]", async () => {
			const container = document.createElement("div");
			container.setAttribute("data-terminal-container", "");
			const input = document.createElement("input");
			input.type = "text";
			container.appendChild(input);
			document.body.appendChild(container);

			const id = terminalsStore.add({
				sessionId: "sess-ct",
				fontSize: 14,
				name: "CanvasTerminal",
				cwd: null,
				awaitingInput: null,
			});
			terminalsStore.setActive(id);
			input.focus();

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(input.value).toBe("");
				expect(mockPty.write).toHaveBeenCalledWith("sess-ct", "hello world");
			} finally {
				document.body.removeChild(container);
			}
		});

		it("routes to PTY when focus is on a textarea inside .xterm", async () => {
			const container = document.createElement("div");
			container.classList.add("xterm");
			const textarea = document.createElement("textarea");
			container.appendChild(textarea);
			document.body.appendChild(container);

			const id = terminalsStore.add({
				sessionId: "sess-xt",
				fontSize: 14,
				name: "XtermTerminal",
				cwd: null,
				awaitingInput: null,
			});
			terminalsStore.setActive(id);
			textarea.focus();

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(textarea.value).toBe("");
				expect(mockPty.write).toHaveBeenCalledWith("sess-xt", "hello world");
			} finally {
				document.body.removeChild(container);
			}
		});

		it("inserts into focused textarea instead of terminal", async () => {
			const textarea = document.createElement("textarea");
			textarea.value = "existing ";
			textarea.selectionStart = 9;
			textarea.selectionEnd = 9;
			document.body.appendChild(textarea);
			textarea.focus();

			try {
				// Focus captured at start time
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(textarea.value).toBe("existing hello world");
				expect(mockPty.write).not.toHaveBeenCalled();
				expect(mockSetStatusInfo).toHaveBeenCalledWith("Ready");
			} finally {
				document.body.removeChild(textarea);
			}
		});

		it("inserts into focused input instead of terminal", async () => {
			const input = document.createElement("input");
			input.type = "text";
			input.value = "";
			document.body.appendChild(input);
			input.focus();

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(input.value).toBe("hello world");
				expect(mockPty.write).not.toHaveBeenCalled();
				expect(mockSetStatusInfo).toHaveBeenCalledWith("Ready");
			} finally {
				document.body.removeChild(input);
			}
		});

		it("replaces selected text in focused textarea", async () => {
			const textarea = document.createElement("textarea");
			textarea.value = "replace THIS please";
			textarea.selectionStart = 8;
			textarea.selectionEnd = 12;
			document.body.appendChild(textarea);
			textarea.focus();

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(textarea.value).toBe("replace hello world please");
				expect(mockPty.write).not.toHaveBeenCalled();
			} finally {
				document.body.removeChild(textarea);
			}
		});
	});

	describe("autoSend", () => {
		it("sends command to terminal when autoSend is enabled", async () => {
			await setAutoSend(true);
			const id = terminalsStore.add({
				sessionId: "sess-1",
				fontSize: 14,
				name: "Test",
				cwd: null,
				awaitingInput: null,
			});
			terminalsStore.setActive(id);

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			// sendCommand writes text + Enter sequence to PTY
			expect(mockPty.write).toHaveBeenCalled();
			const calls = mockPty.write.mock.calls.map((c: unknown[]) => c[1]).join("");
			expect(calls).toContain("hello world");
		});

		it("does NOT auto-submit when focused on a textarea", async () => {
			await setAutoSend(true);
			const textarea = document.createElement("textarea");
			textarea.value = "";
			document.body.appendChild(textarea);
			textarea.focus();
			const enterSpy = vi.fn();
			textarea.addEventListener("keydown", enterSpy);

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(textarea.value).toBe("hello world");
				expect(enterSpy).not.toHaveBeenCalled();
				expect(mockPty.write).not.toHaveBeenCalled();
			} finally {
				textarea.removeEventListener("keydown", enterSpy);
				document.body.removeChild(textarea);
			}
		});

		it("does NOT auto-submit when focused on an input", async () => {
			await setAutoSend(true);
			const input = document.createElement("input");
			input.type = "text";
			document.body.appendChild(input);
			input.focus();
			const enterSpy = vi.fn();
			input.addEventListener("keydown", enterSpy);

			try {
				await dictation.handleDictationStart();
				await dictation.handleDictationStop();

				expect(input.value).toBe("hello world");
				expect(enterSpy).not.toHaveBeenCalled();
				expect(mockPty.write).not.toHaveBeenCalled();
			} finally {
				input.removeEventListener("keydown", enterSpy);
				document.body.removeChild(input);
			}
		});
	});

	describe("push-to-talk race condition", () => {
		it("stop waits for slow start before proceeding", async () => {
			// Simulate slow startRecording (model loading, mic init)
			let resolveStart: (() => void) | null = null;
			mockDictationStore.startRecording.mockImplementationOnce(
				() =>
					new Promise<void>((resolve) => {
						resolveStart = () => {
							mockDictationStore.state.recording = true;
							resolve();
						};
					}),
			);

			// Start fires (key press) — does NOT await (simulates keyboard handler fire-and-forget)
			const startDone = dictation.handleDictationStart();

			// Flush microtasks so start progresses past refreshStatus into startRecording
			await new Promise((r) => setTimeout(r, 0));

			// Stop fires (key release) before start resolves
			const stopDone = dictation.handleDictationStop();

			// Now let start resolve
			expect(resolveStart).not.toBeNull();
			resolveStart!();

			await startDone;
			await stopDone;

			// Stop should have waited for start and then called stopRecording
			expect(mockDictationStore.stopRecording).toHaveBeenCalled();
		});

		it("stop bails when start failed", async () => {
			mockDictationStore.startRecording.mockRejectedValueOnce(new Error("no mic"));

			await dictation.handleDictationStart();
			await dictation.handleDictationStop();

			// Start failed → stop should not call stopRecording
			expect(mockDictationStore.stopRecording).not.toHaveBeenCalled();
		});

		it("captures focus target at start time, not stop time", async () => {
			// Focus a textarea at start time
			const textarea = document.createElement("textarea");
			textarea.value = "";
			document.body.appendChild(textarea);
			textarea.focus();

			let resolveStart: (() => void) | null = null;
			mockDictationStore.startRecording.mockImplementationOnce(
				() =>
					new Promise<void>((resolve) => {
						resolveStart = () => {
							mockDictationStore.state.recording = true;
							resolve();
						};
					}),
			);

			const startDone = dictation.handleDictationStart();

			// Flush microtasks so start progresses past refreshStatus into startRecording
			await new Promise((r) => setTimeout(r, 0));

			// Focus shifts away before stop
			textarea.blur();

			const stopDone = dictation.handleDictationStop();

			expect(resolveStart).not.toBeNull();
			resolveStart!();

			await startDone;
			await stopDone;

			try {
				// Text should still be inserted into the textarea (captured at start)
				expect(textarea.value).toBe("hello world");
				expect(mockPty.write).not.toHaveBeenCalled();
			} finally {
				document.body.removeChild(textarea);
			}
		});
	});
});
