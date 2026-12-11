import { SESSION_STATUS_LABELS, type SessionStatus } from "../utils/deriveStatus";
import styles from "./StatusBadge.module.css";

export type { SessionStatus } from "../utils/deriveStatus";

interface StatusBadgeProps {
	status: SessionStatus;
}

export function StatusBadge(props: StatusBadgeProps) {
	return (
		<span
			class={styles.badge}
			classList={{
				[styles.idle]: props.status === "idle",
				[styles.busy]: props.status === "busy",
				[styles.background]: props.status === "background",
				[styles.question]: props.status === "question",
				[styles.stalled]: props.status === "stalled",
				[styles.error]: props.status === "error",
				[styles.unseen]: props.status === "unseen",
			}}
		>
			{SESSION_STATUS_LABELS[props.status]}
		</span>
	);
}
