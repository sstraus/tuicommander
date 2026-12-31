/** Bound phone command acceptance and explicit draft transfers, not unrelated backend RPCs. */
export async function withAgentRequestDeadline<T>(request: (signal: AbortSignal) => Promise<T>): Promise<T> {
	const controller = new AbortController();
	let timer: ReturnType<typeof setTimeout>;
	try {
		return await new Promise<T>((resolve, reject) => {
			timer = setTimeout(() => {
				const error = new Error("Send timed out. Your draft is kept; retry sends the same request.");
				controller.abort(error);
				reject(error);
			}, 10_000);
			request(controller.signal).then(resolve, reject);
		});
	} finally {
		clearTimeout(timer!);
	}
}
