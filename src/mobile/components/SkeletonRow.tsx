import styles from "../screens/SessionsScreen.module.css";

/** Placeholder of one list row that is still loading. */
export function SkeletonRow() {
	return (
		<div class={styles.skeleton}>
			<div class={styles.skeletonIcon} />
			<div class={styles.skeletonBody}>
				<div class={styles.skeletonLine} style={{ width: "40%" }} />
				<div class={styles.skeletonLine} style={{ width: "60%" }} />
			</div>
		</div>
	);
}
