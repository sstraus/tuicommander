import { For } from "solid-js";
import { Button } from "../../components/ui/Button";
import { SESSION_STATUS_LABELS, type SessionStatus } from "../utils/deriveStatus";
import styles from "./HeroMetrics.module.css";

interface HeroMetricsProps {
	workingCount: number;
	idleCount: number;
	awaitingCount: number;
	selectedStates?: ReadonlySet<SessionStatus>;
	onToggleState?: (status: SessionStatus) => void;
}

export function HeroMetrics(props: HeroMetricsProps) {
	return (
		<div class={styles.row}>
			<For each={["busy", "idle", "question"] as const}>
				{(status) => (
					<Button
						class={styles.card}
						geometry="stretch"
						data-testid="metric-card"
						aria-pressed={props.selectedStates?.has(status) ?? false}
						onClick={() => props.onToggleState?.(status)}
					>
						<span class={styles.content}>
							<span class={styles.number} data-testid="metric-number">
								{status === "busy" ? props.workingCount : status === "idle" ? props.idleCount : props.awaitingCount}
							</span>
							<span class={styles.label} data-testid="metric-label">
								{SESSION_STATUS_LABELS[status]}
							</span>
						</span>
					</Button>
				)}
			</For>
		</div>
	);
}
