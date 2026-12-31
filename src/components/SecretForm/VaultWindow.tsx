import { createSignal, For, type JSX, onMount, Show } from "solid-js";
import type { VaultChange, VaultKey, VaultSource, VaultView } from "../../types/vault";
import { dayLabel } from "../../utils/vaultText";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SegmentedControl } from "../ui/SegmentedControl";
import "./VaultWindow.css";

function Field(props: { label: string; children: JSX.Element }) {
	return (
		<div class="vault-field">
			<div class="vault-field-label">{props.label}</div>
			<div class="vault-field-body">{props.children}</div>
		</div>
	);
}

function savedLabel(key: VaultKey): string {
	if (key.source === "damaged") return "Damaged";
	return `${key.source === "value" ? "Saved" : "1Password reference saved"} ${dayLabel(key.saved_ms)}`;
}

/** Reads the typed source once and empties the inputs: no signal holds a value. */
type TakeSource = () => VaultSource;

function SourceFields(props: { take: (take: TakeSource) => void }) {
	const [kind, setKind] = createSignal<VaultSource["kind"]>("value");
	let value: HTMLInputElement | undefined;
	let reference: HTMLInputElement | undefined;
	let account: HTMLInputElement | undefined;
	const drain = (input: HTMLInputElement | undefined) => {
		const text = input?.value ?? "";
		if (input) input.value = "";
		return text;
	};
	props.take(() =>
		kind() === "value"
			? { kind: "value", value: drain(value) }
			: { kind: "one_password", reference: drain(reference).trim(), account: drain(account).trim() || null },
	);
	return (
		<>
			<SegmentedControl
				aria-label="Source"
				options={[
					{ id: "value", label: "Value" },
					{ id: "one_password", label: "1Password reference" },
				]}
				value={kind()}
				onChange={setKind}
			/>
			<Show
				when={kind() === "value"}
				fallback={
					<>
						<Input
							ref={(input) => (reference = input)}
							aria-label="Reference"
							class="vault-mono"
							placeholder="op://vault/item/field"
							autocomplete="off"
							spellcheck={false}
						/>
						<Input
							ref={(input) => (account = input)}
							aria-label="1Password account"
							placeholder="Default account"
							autocomplete="off"
						/>
					</>
				}
			>
				<Input ref={(input) => (value = input)} aria-label="Value" type="password" autocomplete="off" />
			</Show>
		</>
	);
}

function Dialog(props: { title: string; children: JSX.Element; actions: JSX.Element }) {
	return (
		<div class="vault-overlay">
			<div class="vault-dialog" role="dialog" aria-modal="true" aria-label={props.title}>
				<h2>{props.title}</h2>
				<div class="vault-dialog-content">{props.children}</div>
				<div class="vault-dialog-actions">{props.actions}</div>
			</div>
		</div>
	);
}

/** The private native window where the person manages saved keys. Every action is
 * one call to Rust, which answers with the whole state; no reply holds a value. */
export function VaultWindow(props: { startAdding: boolean; change: (change: VaultChange) => Promise<VaultView> }) {
	const [view, setView] = createSignal<VaultView>();
	const [selected, setSelected] = createSignal<string | null>(null);
	const [adding, setAdding] = createSignal(props.startAdding);
	const [dialog, setDialog] = createSignal<"replace" | "delete" | null>(null);
	const [error, setError] = createSignal("");
	const [busy, setBusy] = createSignal(false);
	let name: HTMLInputElement | undefined;
	let takeSource: TakeSource | undefined;

	const current = () => view()?.keys.find((key) => key.name === selected());
	const show = (key: VaultKey | undefined) => {
		setAdding(false);
		setSelected(key?.name ?? null);
		setDialog(null);
		setError("");
	};
	const startAdding = () => {
		show(undefined);
		setAdding(true);
	};
	const apply = async (change: VaultChange): Promise<VaultView | undefined> => {
		setBusy(true);
		setError("");
		try {
			const next = await props.change(change);
			setView(next);
			return next;
		} catch (cause) {
			setError(typeof cause === "string" ? cause : "The change failed. Close this window and open it again.");
			return undefined;
		} finally {
			setBusy(false);
		}
	};
	onMount(async () => {
		const first = await apply({ action: "read" });
		if (first && !adding()) show(first.keys[0]);
	});

	const add = async () => {
		const keyName = name?.value.trim() ?? "";
		if (!takeSource) return;
		const next = await apply({ action: "add", name: keyName, source: takeSource() });
		if (next) show(next.keys.find((key) => key.name === keyName));
	};
	const replace = async (key: VaultKey) => {
		if (takeSource && (await apply({ action: "replace", name: key.name, source: takeSource() }))) setDialog(null);
	};
	const remove = async (key: VaultKey) => {
		const next = await apply({ action: "delete", name: key.name });
		if (next) show(next.keys[0]);
	};
	const alert = () => (
		<Show when={error()}>
			<p role="alert">{error()}</p>
		</Show>
	);
	return (
		<div class="vault-window">
			<aside>
				<div class="vault-keys">
					<For each={view()?.keys}>
						{(key) => (
							<button
								type="button"
								data-control-layout="row"
								class="vault-key"
								classList={{ active: key.name === selected() }}
								aria-current={key.name === selected()}
								title={key.name}
								onClick={() => show(key)}
							>
								{key.name}
							</button>
						)}
					</For>
				</div>
				<Button onClick={startAdding} disabled={!view()}>
					Add key
				</Button>
			</aside>
			<main>
				<Show when={view()} fallback={<div class="vault-fields">{alert()}</div>}>
					{(loaded) => (
						<>
							<Show when={adding()}>
								<h1>Add key</h1>
								<div class="vault-fields">
									<Field label="Name">
										<Input
											ref={(input) => (name = input)}
											aria-label="Name"
											class="vault-mono"
											autocomplete="off"
											spellcheck={false}
										/>
									</Field>
									<Field label="Value">
										<SourceFields take={(take) => (takeSource = take)} />
									</Field>
									{alert()}
								</div>
								<footer>
									<span class="vault-spacer" />
									<Button onClick={() => show(loaded().keys[0])}>Cancel</Button>
									<Button variant="primary" disabled={busy()} onClick={() => void add()}>
										Save
									</Button>
								</footer>
							</Show>
							<Show when={!adding() && current()}>
								{(key) => (
									<>
										<h1 class="vault-mono">{key().name}</h1>
										<div class="vault-fields">
											<Field label="Value">
												<div class="vault-saved">
													<span>{savedLabel(key())}</span>
													<Button onClick={() => setDialog("replace")}>Replace</Button>
												</div>
											</Field>
											<Show when={!dialog()}>{alert()}</Show>
										</div>
										<footer>
											<Button class="vault-delete" onClick={() => setDialog("delete")}>
												Delete key
											</Button>
										</footer>
										<Show when={dialog() === "replace"}>
											<Dialog
												title="Replace value"
												actions={
													<>
														<Button onClick={() => setDialog(null)}>Cancel</Button>
														<Button variant="primary" disabled={busy()} onClick={() => void replace(key())}>
															Replace
														</Button>
													</>
												}
											>
												<p class="vault-mono">{key().name}</p>
												<SourceFields take={(take) => (takeSource = take)} />
												{alert()}
											</Dialog>
										</Show>
										<Show when={dialog() === "delete"}>
											<Dialog
												title="Delete key?"
												actions={
													<>
														<Button onClick={() => setDialog(null)}>Cancel</Button>
														<Button variant="danger" disabled={busy()} onClick={() => void remove(key())}>
															Delete
														</Button>
													</>
												}
											>
												<p class="vault-mono">{key().name}</p>
												{alert()}
											</Dialog>
										</Show>
									</>
								)}
							</Show>
						</>
					)}
				</Show>
			</main>
		</div>
	);
}
