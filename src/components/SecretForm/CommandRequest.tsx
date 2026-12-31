import { createSignal, type JSX, onCleanup, Show } from "solid-js";
import { commandText } from "../../utils/vaultText";
import { Button } from "../ui/Button";
import type { PrivateForm } from "./SecretForm";

export type CommandAnswer = "declined" | "once" | "always";

function Row(props: { label: string; value?: string | null; mono?: boolean }) {
	return (
		<Show when={props.value}>
			<dt>{props.label}</dt>
			<dd classList={{ "secret-mono": props.mono }}>{props.value}</dd>
		</Show>
	);
}

/** One exact command that asks for keys: refuse it, allow it once, or until TUIC exits. */
export function CommandRequest(props: {
	form: PrivateForm;
	argv: string[];
	onAnswer: (answer: CommandAnswer) => void;
	children?: JSX.Element;
}) {
	const opened = Date.now();
	const [now, setNow] = createSignal(opened);
	const timer = setInterval(() => setNow(Date.now()), 5000);
	onCleanup(() => clearInterval(timer));
	const expires = () => {
		const seconds = (props.form.expires_in_s ?? 0) - (now() - opened) / 1000;
		if (seconds <= 0) return "Expired";
		return seconds < 60 ? "Expires in less than 1 min" : `Expires in ${Math.floor(seconds / 60)} min`;
	};
	return (
		<>
			<dl class="secret-request">
				<Row label="Reason" value={props.form.reason} />
				<Row
					label={props.form.fields.length > 1 ? "Keys" : "Key"}
					value={props.form.fields.map((field) => field.name).join(", ")}
					mono
				/>
				<Row label="Directory" value={props.form.cwd} mono />
			</dl>
			<div class="secret-label">Command</div>
			<pre>{commandText(props.argv)}</pre>
			<p class="secret-warning">This command can send the key anywhere</p>
			{props.children}
			<p class="secret-expires">{expires()}</p>
			<div class="secret-answers">
				<Button onClick={() => props.onAnswer("declined")}>Decline</Button>
				<span class="secret-spacer" />
				<Button onClick={() => props.onAnswer("always")}>Always allow</Button>
				<Button variant="primary" onClick={() => props.onAnswer("once")}>
					Allow once
				</Button>
			</div>
		</>
	);
}
