import { createEffect, createSignal, For, on, Show } from "solid-js";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import type { FieldSchema, JsonValue, ObjectSchema } from "./catalogTypes";

/** Edits literals only. Backend resolves defaults and validates the declared type. */
export function SchemaFields(props: {
	schema: ObjectSchema;
	multilineStrings?: boolean;
	values: Record<string, JsonValue>;
	onChange: (values: Record<string, JsonValue>) => void;
	onFieldError?: (field: string, error: string) => void;
}) {
	const set = (name: string, value: JsonValue) => props.onChange({ ...props.values, [name]: value });
	const unset = (name: string) => {
		const { [name]: _removed, ...rest } = props.values;
		props.onChange(rest);
	};
	return (
		<For each={Object.entries(props.schema.fields)}>
			{([name, schema]) => {
				const value = () => (Object.hasOwn(props.values, name) ? props.values[name] : schema.default);
				const [reset, setReset] = createSignal(0);
				return (
					<div>
						<label>
							{name} · {schema.value_type}
							{schema.required ? " · required" : " · optional"}
							<Show
								when={schema.value_type === "string"}
								fallback={
									<Show
										when={schema.value_type === "boolean"}
										fallback={
											<JsonField
												name={name}
												schema={schema}
												value={value()}
												reset={reset()}
												onChange={(next) => set(name, next)}
												onUnset={() => unset(name)}
												onError={props.onFieldError ? (error) => props.onFieldError?.(name, error) : undefined}
											/>
										}
									>
										<Select
											aria-label={name}
											value={value() === null ? "" : String(value())}
											onChange={(event) => {
												if (event.currentTarget.value === "") unset(name);
												else set(name, event.currentTarget.value === "true");
											}}
										>
											<option value="">Unset</option>
											<option value="true">True</option>
											<option value="false">False</option>
										</Select>
									</Show>
								}
							>
								<Show
									when={props.multilineStrings}
									fallback={
										<Input
											aria-label={name}
											value={typeof value() === "string" ? String(value()) : ""}
											onInput={(event) => set(name, event.currentTarget.value)}
										/>
									}
								>
									<Textarea
										aria-label={name}
										rows={1}
										autoGrow
										value={typeof value() === "string" ? String(value()) : ""}
										onInput={(event) => set(name, event.currentTarget.value)}
									/>
								</Show>
							</Show>
						</label>
						<Button
							type="button"
							aria-label={`Use default / unset ${name}`}
							onClick={() => {
								unset(name);
								setReset((value) => value + 1);
							}}
							disabled={!Object.hasOwn(props.values, name)}
						>
							Use default
						</Button>
					</div>
				);
			}}
		</For>
	);
}

function JsonField(props: {
	name: string;
	schema: FieldSchema;
	value: JsonValue;
	reset: number;
	onChange: (value: JsonValue) => void;
	onUnset: () => void;
	onError?: (error: string) => void;
}) {
	const [error, setError] = createSignal("");
	// The test path keeps the editor's exact text while validating before any click or keyboard activation.
	const display = () => (props.onError && props.value === null ? "" : JSON.stringify(props.value, null, 2));
	const [text, setText] = createSignal(display());
	createEffect(
		on(
			() => props.reset,
			() => {
				setText(display());
				setError("");
				props.onError?.("");
			},
			{ defer: true },
		),
	);
	function parse(raw: string) {
		try {
			if (props.onError && !raw.trim()) props.onUnset();
			else props.onChange(JSON.parse(raw));
			setError("");
			props.onError?.("");
		} catch {
			const message = `${props.name}: enter valid JSON for ${props.schema.value_type}`;
			setError(message);
			props.onError?.(message);
		}
	}
	return (
		<>
			<Textarea
				aria-label={props.name}
				value={props.onError ? text() : JSON.stringify(props.value, null, 2)}
				onInput={
					props.onError
						? (event) => {
								const raw = event.currentTarget.value;
								setText(raw);
								parse(raw);
							}
						: undefined
				}
				onChange={props.onError ? undefined : (event) => parse(event.currentTarget.value)}
			/>
			<Show when={error()}>
				<span role="alert">{error()}</span>
			</Show>
		</>
	);
}
