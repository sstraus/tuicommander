/** Shared fixtures for the acpClient tests: ids, snapshots, frames and a fake stream transport. */

import type { AcpStreamHandle, AcpStreamOptions } from "../../services/acpStream";
import type { AcpConnectionSnapshot, AcpStreamFrame } from "../../types/acp";

export const CONNECTION = "01932d5e-0000-7000-8000-0000000000c1";
export const SESSION = "01932d5e-0000-7000-8000-0000000000aa";
export const ROOT = "/repo";

export function snapshot(overrides: Partial<AcpConnectionSnapshot> = {}): AcpConnectionSnapshot {
	return {
		connectionId: CONNECTION,
		generation: 1,
		state: "ready",
		agentInfo: { name: "ego", version: "0.1.0" },
		capabilities: null,
		attachments: [],
		earliestSequence: 1,
		latestSequence: 1,
		settlement: null,
		...overrides,
	};
}

/** Every stream the client opened, in order, with the frames it was given. */
export class FakeStreams {
	opened: AcpStreamOptions[] = [];
	closed = 0;
	private failNext = 0;

	readonly open = async (options: AcpStreamOptions): Promise<AcpStreamHandle> => {
		this.opened.push(options);
		if (this.failNext > 0) {
			this.failNext -= 1;
			throw new Error("the stream refused to open");
		}
		return { close: () => void (this.closed += 1) };
	};

	failOpens(times: number): void {
		this.failNext = times;
	}

	get last(): AcpStreamOptions {
		const last = this.opened.at(-1);
		if (!last) throw new Error("no stream was opened");
		return last;
	}

	/** The newest stream opened for one connection, for tests with several. */
	for(connectionId: string): AcpStreamOptions {
		const found = [...this.opened].reverse().find((options: AcpStreamOptions) => options.connectionId === connectionId);
		if (!found) throw new Error(`no stream was opened for ${connectionId}`);
		return found;
	}

	deliver(frame: AcpStreamFrame): void {
		this.last.onFrame(frame);
	}

	drop(): void {
		this.last.onDropped?.();
	}
}

export function frame(sequence: number): Extract<AcpStreamFrame, { kind: "event" }> {
	return {
		kind: "event",
		connectionId: CONNECTION,
		generation: 1,
		sequence,
		sessionId: SESSION,
		turnId: null,
		event: { kind: "turnStarted" },
	};
}

export const GAP: AcpStreamFrame = {
	kind: "gap",
	code: "stream_gap",
	message: "sequence 3 is no longer held",
	connectionId: CONNECTION,
	sessionId: null,
	operation: null,
	retryable: false,
};

/** Answer each command with what its Rust counterpart returns. */
export function answering(overrides: Record<string, unknown> = {}) {
	return (command: string) => {
		if (command in overrides) return Promise.resolve(overrides[command]);
		switch (command) {
			case "acp_connect":
			case "acp_reconnect":
			case "acp_connection_snapshot":
				return Promise.resolve(snapshot());
			case "acp_pending_interactions":
				return Promise.resolve([]);
			case "acp_session_new":
			case "acp_session_load":
				return Promise.resolve({ sessionId: SESSION, state: "idle", cwd: ROOT });
			default:
				return Promise.resolve(undefined);
		}
	};
}
