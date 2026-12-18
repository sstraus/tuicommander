import type { Component } from "solid-js";
import { cx } from "../../utils/cx";
import { PR_READINESS_SEVERITY, type PrReadinessKind } from "../../utils/prReadiness";
import s from "./StatusBadge.module.css";

export type BadgeVariant =
	| "default"
	| "success"
	| "warning"
	| "error"
	| "info"
	| "branch"
	| "pr"
	| "ci"
	| "merged"
	| "closed";

export interface StatusBadgeProps {
	label: string;
	variant?: BadgeVariant;
	title?: string;
	onClick?: () => void;
	onContextMenu?: (event: MouseEvent) => void;
}

const VARIANT_MAP: Record<string, string> = {
	branch: s.branch,
	pr: s.pr,
	merged: s.merged,
	closed: s.closed,
	ci: s.ci,
	info: s.info,
	success: s.success,
	error: s.error,
	warning: s.warning,
};

export const StatusBadge: Component<StatusBadgeProps> = (props) => {
	const variant = () => props.variant || "default";

	return (
		<span
			class={cx(s.badge, VARIANT_MAP[variant()])}
			data-testid="status-badge"
			data-variant={variant()}
			title={props.title}
			onClick={props.onClick}
			onContextMenu={props.onContextMenu}
			style={{ cursor: props.onClick ? "pointer" : "default" }}
		>
			{props.label}
		</span>
	);
};

/** GitHub branch status badge */
export interface BranchBadgeProps {
	branch: string;
	ahead: number;
	behind: number;
	onClick?: () => void;
}

export const BranchBadge: Component<BranchBadgeProps> = (props) => {
	const label = () => {
		let text = `⎇ ${props.branch}`;
		if (props.ahead > 0 && props.behind > 0) {
			text += ` ↑${props.ahead} ↓${props.behind}`;
		} else if (props.ahead > 0) {
			text += ` ↑${props.ahead}`;
		} else if (props.behind > 0) {
			text += ` ↓${props.behind}`;
		}
		return text;
	};

	const variant = () => (props.ahead > 0 ? "info" : "branch");
	const title = () => (props.onClick ? "Click to rename branch" : props.branch);

	return <StatusBadge label={label()} variant={variant()} title={title()} onClick={props.onClick} />;
};

/** PR status badge. The variant comes from the shared readiness verdict (utils/prReadiness),
 *  never from raw mergeable/merge-state fields, so it cannot disagree with the sidebar badge. */
export interface PrBadgeProps {
	number: number;
	title: string;
	readiness: PrReadinessKind;
	onClick?: () => void;
	onContextMenu?: (event: MouseEvent) => void;
}

export const PrBadge: Component<PrBadgeProps> = (props) => {
	const variant = (): BadgeVariant => {
		if (props.readiness === "merged") return "merged";
		if (props.readiness === "closed") return "closed";
		switch (PR_READINESS_SEVERITY[props.readiness]) {
			case "critical":
				return "error";
			case "warn":
				return "warning";
			case "ok":
				return "success";
			default:
				return "pr";
		}
	};

	const titleText = () => (props.onClick ? `${props.title} (click to open)` : props.title);

	return (
		<StatusBadge
			label={`PR #${props.number}`}
			variant={variant()}
			title={titleText()}
			onClick={props.onClick}
			onContextMenu={props.onContextMenu}
		/>
	);
};

/** CI status badge */
export interface CiBadgeProps {
	status: string;
	conclusion: string | null;
	workflowName: string;
}

export const CiBadge: Component<CiBadgeProps> = (props) => {
	const state = () => props.conclusion || props.status;

	const variant = (): BadgeVariant => {
		switch (state().toLowerCase()) {
			case "success":
				return "success";
			case "failure":
				return "error";
			case "pending":
			case "queued":
				return "warning";
			default:
				return "ci";
		}
	};

	const label = () => {
		switch (state().toLowerCase()) {
			case "success":
				return "CI passed";
			case "failure":
				return "CI failed";
			default:
				return `CI ${state()}`;
		}
	};

	return <StatusBadge label={label()} variant={variant()} title={props.workflowName} />;
};
