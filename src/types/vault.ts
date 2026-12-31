/** Saved keys. No shape here carries a value back to a window. */
export type VaultSource =
	| { kind: "value"; value: string }
	| { kind: "one_password"; reference: string; account: string | null };

export type VaultKey = { name: string } & (
	| { source: VaultSource["kind"]; saved_ms: number }
	| { source: "damaged"; saved_ms: null }
);

export interface VaultView {
	keys: VaultKey[];
}

/** One change the person makes in the private window. */
export type VaultChange =
	| { action: "read" }
	| { action: "add"; name: string; source: VaultSource }
	| { action: "replace"; name: string; source: VaultSource }
	| { action: "delete"; name: string };

/** The read-only list in Settings. */
export interface VaultOverview {
	readable: boolean;
	keys: ({ name: string } & (
		| { damaged: false; created_ms: number; last_use_ms: number | null }
		| { damaged: true; created_ms: null; last_use_ms: null }
	))[];
}
