import { createSignal } from "solid-js";
import type { AgentType } from "../agents";
import { invoke } from "../invoke";
import { appLogger } from "../stores/appLogger";

/** Agent binary detection result */
interface AgentDetection {
	path: string | null;
	version: string | null;
}

/** Agent availability status */
export interface AgentAvailability {
	type: AgentType;
	available: boolean;
	path: string | null;
	version: string | null;
}

/** Binary name for each agent type */
const AGENT_BINARIES: Record<AgentType, string> = {
	claude: "claude",
	agy: "agy",
	opencode: "opencode",
	codex: "codex",
	amp: "amp",
	cursor: "cursor-agent",
	goose: "goose",
	grok: "grok",
	droid: "droid",
	pi: "pi",
	ego: "ego",
	git: "git",
	api: "", // Not a binary — LLM API is always "available"
};

async function detectAgentAvailability(connectionId?: string): Promise<AgentAvailability[]> {
	const binaries = Object.values(AGENT_BINARIES).filter((binary) => binary.length > 0);
	const results = await invoke<Record<string, AgentDetection>>("detect_all_agent_binaries", { binaries }, connectionId);
	return Object.entries(AGENT_BINARIES).map(([agentType, binary]) => {
		const det = binary ? results[binary] : undefined;
		return {
			type: agentType as AgentType,
			available: det?.path !== null && det?.path !== undefined,
			path: det?.path ?? null,
			version: det?.version ?? null,
		};
	});
}

/** Query a daemon without changing the desktop detection state. */
export async function detectAvailableAgentsOn(connectionId: string): Promise<AgentAvailability[]> {
	return (await detectAgentAvailability(connectionId)).filter((entry) => entry.available);
}

/** Agent detection hook */
export function useAgentDetection() {
	const [detections, setDetections] = createSignal<Map<AgentType, AgentAvailability>>(new Map());
	const [loading, setLoading] = createSignal(false);

	/** Detect all agents in a single batch call (fast, no version detection) */
	async function detectAll(): Promise<void> {
		setLoading(true);

		try {
			const detected = await detectAgentAvailability();
			setDetections(new Map(detected.map((entry) => [entry.type, entry])));
		} catch (err) {
			appLogger.error("app", "Failed to detect agents", err);
		} finally {
			setLoading(false);
		}
	}

	/** Detect version for a single agent (lazy, called on expand) */
	async function detectVersion(type: AgentType): Promise<void> {
		const current = detections().get(type);
		const binary = AGENT_BINARIES[type];
		if (!current?.available || current.version || !binary) return;

		try {
			const result = await invoke<AgentDetection>("detect_agent_binary", {
				binary,
			});
			if (result.version) {
				const newMap = new Map(detections());
				newMap.set(type, { ...current, version: result.version });
				setDetections(newMap);
			}
		} catch {
			// Keep the availability result; this failed probe leaves the version unset.
		}
	}

	/** Get detection result for an agent */
	function getDetection(type: AgentType): AgentAvailability | undefined {
		return detections().get(type);
	}

	/** Check if an agent is available */
	function isAvailable(type: AgentType): boolean {
		const detection = detections().get(type);
		return detection?.available ?? false;
	}

	/** Get all available agents */
	function getAvailable(): AgentAvailability[] {
		return Array.from(detections().values()).filter((d) => d.available);
	}

	return {
		detections,
		loading,
		detectAll,
		detectVersion,
		getDetection,
		isAvailable,
		getAvailable,
	};
}
