import { type Component, createEffect, Show } from "solid-js";
import { t } from "../../i18n";
import { registerModal } from "../../stores/modalStack";
import { Button } from "../ui/Button";
import { ColorSwatchPicker } from "./ColorSwatchPicker";
import { DEFAULT_COLOR_PRESETS } from "./colorPresets";
import d from "./dialog.module.css";

export interface ColorPickerDialogProps {
	visible: boolean;
	title: string;
	currentColor: string;
	onClose: () => void;
	onConfirm: (color: string) => void;
}

export const ColorPickerDialog: Component<ColorPickerDialogProps> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	createEffect(() => {
		if (!props.visible) return;

		// Escape-to-close is handled centrally (stores/modalStack): registering routes
		// Escape to props.onClose AND stops it reaching the terminal underneath.
		registerModal(props.onClose, () => modalRoot);
	});

	const handleChange = (color: string) => {
		props.onConfirm(color);
		props.onClose();
	};

	return (
		<Show when={props.visible}>
			<div class={d.overlay} onClick={props.onClose}>
				<div ref={modalRoot} class={d.popover} onClick={(e) => e.stopPropagation()}>
					<div class={d.header}>
						<h4>{props.title}</h4>
					</div>
					<div class={d.body}>
						<ColorSwatchPicker color={props.currentColor} presets={DEFAULT_COLOR_PRESETS} onChange={handleChange} />
					</div>
					<div class={d.actions}>
						<Button onClick={props.onClose}>{t("colorPickerDialog.cancel", "Cancel")}</Button>
					</div>
				</div>
			</div>
		</Show>
	);
};
