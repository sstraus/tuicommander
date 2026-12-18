import { createEffect, Show } from "solid-js";
import { t } from "../../i18n";
import { type HandContext, handTo } from "../../stores/handTo";
import { repositoriesStore } from "../../stores/repositories";
import { ContextMenu, type ContextMenuItem } from "../ContextMenu";
import { Button } from "../ui/Button";

export function handToItems(context: HandContext): ContextMenuItem[] {
	return (handTo.state.targets[context.path] ?? []).map((target) => ({
		label: target.disabled && target.disabledReason ? `${target.label} · ${target.disabledReason}` : target.label,
		disabled: target.disabled,
		action: () => void handTo.hand(context, target.id),
	}));
}
export function handToSubmenu(context: HandContext): ContextMenuItem {
	return { label: t("bots.handTo", "Hand to"), action: () => {}, children: handToItems(context) };
}
export function HandReceiptChip(props: { path: string; branch: string }) {
	createEffect(() => {
		if (repositoriesStore.state.activeRepoPath === props.path) {
			repositoriesStore.getRevision(props.path);
			void handTo.refresh(props.path);
		}
	});
	const receipt = () => handTo.state.receipts[props.path]?.[props.branch];
	return (
		<Show when={receipt()}>
			{(value) => (
				<Button
					size="compact"
					variant="ghost"
					title={value().sourceObject.error}
					onClick={(event) => {
						event.stopPropagation();
						handTo.open(value());
					}}
				>
					{value().reference.id} · {value().state}
				</Button>
			)}
		</Show>
	);
}

export function HandToMenuHost() {
	return (
		<Show when={handTo.state.menu}>
			{(menu) => (
				<ContextMenu
					items={[handToSubmenu(menu().context)]}
					x={menu().x}
					y={menu().y}
					visible={true}
					onClose={handTo.closeMenu}
				/>
			)}
		</Show>
	);
}
