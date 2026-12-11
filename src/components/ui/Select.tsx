import { children, createRenderEffect, type JSX, splitProps } from "solid-js";
import { cx } from "../../utils/cx";
import s from "./FormControls.module.css";

export type SelectProps = JSX.SelectHTMLAttributes<HTMLSelectElement> & { compact?: boolean };

/** Keep native keyboard, option, form and mobile picker behavior. */
export function Select(props: SelectProps) {
	const [local, rest] = splitProps(props, ["class", "classList", "children", "value", "compact"]);
	const options = children(() => local.children);
	const element = (
		<select
			{...rest}
			data-form-control
			class={cx(s.control, s.select, local.compact && s.compact, local.class)}
			classList={local.classList}
		>
			{options()}
		</select>
	) as HTMLSelectElement;
	// Solid spreads children before attributes. Apply multiple before inserting
	// options, then value afterwards, or the browser drops the initial selection.
	// Track the options too: a reloaded list replaces the selected <option>, and
	// the browser then falls back to the first one while `value` stays unchanged.
	createRenderEffect(() => {
		options();
		const value = local.value;
		if (value !== undefined) element.value = String(value);
	});
	return element;
}
