import { createResource, createSignal, For, Show } from "solid-js";
import { qrCodeDataUrl } from "../../utils/qrCode";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import { type CommandAnswer, CommandRequest } from "./CommandRequest";
import "./SecretForm.css";

export interface SecretField {
	name: string;
	kind: "username" | "password" | "otp" | "sso";
	display?: string;
}
export interface PrivateForm {
	id: string;
	nonce: string;
	reason: string;
	fields: SecretField[];
	argv: string[] | null;
	mobile_url?: string | null;
	mobile_unavailable?: string | null;
	cwd?: string | null;
	expires_in_s?: number;
	/** Set when the window manages saved keys. */
	vault?: "list" | "add";
}
export interface SecretSubmission {
	nonce: string;
	status: "stored" | "approved" | "declined";
	values: Record<string, string>;
	template: string[] | null;
}

function SecretUrl(props: {
	url: string;
	copyLabel: string;
	copyUrl?: (url: string) => Promise<void>;
	openUrl?: (url: string) => Promise<void>;
}) {
	const [status, setStatus] = createSignal("");
	const isWebUrl = () => {
		try {
			const url = new URL(props.url);
			return url.protocol === "http:" || url.protocol === "https:";
		} catch {
			return false;
		}
	};
	const copy = async () => {
		try {
			await (props.copyUrl ? props.copyUrl(props.url) : navigator.clipboard.writeText(props.url));
			setStatus("Copied");
		} catch {
			setStatus("Copy failed. Select and copy the URL manually.");
		}
	};
	return (
		<Show when={isWebUrl()} fallback={<pre>{props.url}</pre>}>
			<a
				class="secret-phone-url"
				href={props.url}
				target="_blank"
				rel="noopener noreferrer"
				referrerpolicy="no-referrer"
				onClick={(event) => {
					if (!props.openUrl) return;
					event.preventDefault();
					void props.openUrl(props.url).catch(() => setStatus("Could not open the browser. Copy the URL instead."));
				}}
			>
				{props.url}
			</a>
			<Button aria-label={props.copyLabel} onClick={() => void copy()}>
				Copy URL
			</Button>
			<p role="status">{status()}</p>
		</Show>
	);
}

export function SecretForm(props: {
	form: PrivateForm;
	submit: (submission: SecretSubmission) => Promise<void>;
	copyUrl?: (url: string) => Promise<void>;
	openUrl?: (url: string) => Promise<void>;
}) {
	const [closed, setClosed] = createSignal(false);
	const [message, setMessage] = createSignal("");
	const [qr] = createResource(() => !closed() && props.form.mobile_url, qrCodeDataUrl);
	const inputs = new Map<string, HTMLInputElement>();
	const finish = async (declined: boolean, always = false) => {
		const values: Record<string, string> = {};
		let template: string[] | null = null;
		if (!declined && !props.form.argv) {
			for (const [name, input] of inputs) {
				if (!input.value) {
					setMessage("Fill every requested field or decline.");
					return;
				}
				values[name] = input.value;
			}
		}
		if (!declined && props.form.argv && always) template = props.form.argv;
		// Clear native/browser input properties and unmount BEFORE the IPC/fetch.
		// No reactive store, localStorage, log, event or terminal receives a value.
		for (const input of inputs.values()) input.value = "";
		inputs.clear();
		setClosed(true);
		const submission: SecretSubmission = {
			nonce: props.form.nonce,
			status: declined ? "declined" : props.form.argv ? "approved" : "stored",
			values,
			template,
		};
		try {
			await props.submit(submission);
			setMessage("Complete. You can close this window.");
		} catch {
			setMessage("Submission failed or expired. Close this window and request a new form.");
		} finally {
			for (const name of Object.keys(values)) values[name] = "";
			submission.nonce = "";
		}
	};
	const answer = (value: CommandAnswer) => void finish(value === "declined", value === "always");
	const phoneEntry = () => (
		<Show when={props.form.mobile_url || props.form.mobile_unavailable}>
			<Disclosure summary="Open on a trusted browser or phone">
				<Show when={props.form.mobile_url} fallback={<p>{props.form.mobile_unavailable}</p>}>
					<div class="secret-phone-content">
						<div class="secret-phone-link">
							<p>Scan or open this one-time link on a trusted device. Use HTTPS to protect entry in transit.</p>
							<SecretUrl
								url={props.form.mobile_url!}
								copyLabel="Copy form URL"
								copyUrl={props.copyUrl}
								openUrl={props.openUrl}
							/>
						</div>
						<Show
							when={!qr.error && qr()}
							fallback={<p>{qr.error ? "QR unavailable. Open or copy the URL instead." : "Generating QR…"}</p>}
						>
							<img
								class="secret-phone-qr"
								src={qr()!}
								alt="QR code for private secret entry"
								width={160}
								height={160}
							/>
						</Show>
					</div>
				</Show>
			</Disclosure>
		</Show>
	);
	return (
		<section class="private-secret-form">
			<h1>{props.form.argv ? "New command request" : "Private secret entry"}</h1>
			<Show when={!props.form.argv}>
				<p>{props.form.reason}</p>
				<p class="secret-limit">the agent cannot read this value, but a command you approve can send it anywhere</p>
			</Show>
			<Show when={!closed()} fallback={<p role="status">{message() || "Submitting…"}</p>}>
				<Show when={props.form.argv}>
					{(argv) => (
						<CommandRequest form={props.form} argv={argv()} onAnswer={answer}>
							{phoneEntry()}
						</CommandRequest>
					)}
				</Show>
				<Show when={!props.form.argv}>
					<For each={props.form.fields}>
						{(field) => (
							<Show
								when={field.kind !== "sso"}
								fallback={
									<div class="secret-sso">
										<strong>{field.name}</strong>
										<SecretUrl
											url={field.display ?? ""}
											copyLabel={`Copy ${field.name} URL`}
											copyUrl={props.copyUrl}
											openUrl={props.openUrl}
										/>
										<p>Open this link on your trusted device to complete SSO.</p>
									</div>
								}
							>
								<label>
									{field.name}
									<input
										ref={(input) => inputs.set(field.name, input)}
										name={field.name}
										type="password"
										autocomplete="off"
										spellcheck={false}
										autocapitalize="off"
										inputmode={field.kind === "otp" ? "numeric" : "text"}
									/>
								</label>
							</Show>
						)}
					</For>
					{phoneEntry()}
					<p role="alert">{message()}</p>
					<div class="secret-actions">
						<Button onClick={() => void finish(true)}>Decline</Button>
						<Button variant="primary" onClick={() => void finish(false)}>
							Store
						</Button>
					</div>
				</Show>
			</Show>
		</section>
	);
}
