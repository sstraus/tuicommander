import { HttpRpcError } from "../transport/http";

/** Mirrors the Rust `ErrorCode` enum (src-tauri/src/error_code.rs). */
export const ERROR_CODES = [
	"stale_revision", // code
	"not_found", // code
	"head_changed", // code
	"method_not_allowed", // code
	"already_merged", // code
	"conflict", // code
	"invalid", // code
	"forbidden", // code
	"caller_unbound", // code
	"delivery_verification_required", // code
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

/** Prefer the explicit code; older hosts may still send only a tagged error string. */
export function errorCode(error: unknown): ErrorCode | null {
	if (error && typeof error === "object" && "code" in error && typeof error.code === "string") {
		const wireCode = error.code;
		return ERROR_CODES.find((code) => code === wireCode) ?? null;
	}
	const text = error instanceof HttpRpcError ? error.detail : error instanceof Error ? error.message : String(error);
	const head = text.split(": ", 1)[0];
	return ERROR_CODES.find((code) => code === head) ?? null;
}

/** Whether a backend error carries the given code. */
export function hasErrorCode(error: unknown, code: ErrorCode): boolean {
	return errorCode(error) === code;
}
