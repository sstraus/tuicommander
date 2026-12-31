export interface StorageAllocations {
	storageBytes: number;
	backingStores: number;
	typedArrays: number;
	dataViews: number;
}

/** Count new backing storage, not views over an existing input buffer. */
export function measureStorage<T>(run: () => T): { value: T; allocations: StorageAllocations } {
	const NativeBuffer = ArrayBuffer;
	const NativeSharedBuffer = SharedArrayBuffer;
	const NativeDataView = DataView;
	const allocations = { storageBytes: 0, backingStores: 0, typedArrays: 0, dataViews: 0 };
	const counted = new WeakSet<ArrayBufferLike>();
	const originals = new Map<string, PropertyDescriptor>();
	const isBuffer = (value: unknown) => value instanceof NativeBuffer || value instanceof NativeSharedBuffer;
	const count = (buffer: ArrayBufferLike) => {
		if (counted.has(buffer)) return;
		counted.add(buffer);
		allocations.storageBytes += buffer.byteLength;
		allocations.backingStores++;
	};
	const names = [
		"ArrayBuffer",
		"SharedArrayBuffer",
		"DataView",
		"Uint8Array",
		"Uint8ClampedArray",
		"Uint16Array",
		"Uint32Array",
		"Int8Array",
		"Int16Array",
		"Int32Array",
		"Float16Array",
		"Float32Array",
		"Float64Array",
		"BigInt64Array",
		"BigUint64Array",
	];
	try {
		for (const name of names) {
			const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
			const NativeConstructor = Reflect.get(globalThis, name);
			if (!descriptor || typeof NativeConstructor !== "function") continue;
			originals.set(name, descriptor);
			// Vitest exposes some DOM globals through accessors rather than values.
			Object.defineProperty(globalThis, name, {
				configurable: descriptor.configurable,
				enumerable: descriptor.enumerable,
				writable: true,
				value: new Proxy(NativeConstructor, {
					construct(target, args, newTarget) {
						const value = Reflect.construct(target, args, newTarget);
						if (value instanceof NativeBuffer || value instanceof NativeSharedBuffer) count(value);
						else if (NativeBuffer.isView(value)) {
							if (value instanceof NativeDataView) allocations.dataViews++;
							else {
								allocations.typedArrays++;
								if (!isBuffer(args[0])) count(value.buffer);
							}
						}
						return value;
					},
				}),
			});
		}
		return { value: run(), allocations };
	} finally {
		for (const [name, descriptor] of originals) Object.defineProperty(globalThis, name, descriptor);
	}
}

// Rust grid wire contract: 26-byte header, row index/count, 11 bytes/cell.
export function frameBytes(lines: string[]): ArrayBuffer {
	const width = lines[0].length;
	const buffer = new ArrayBuffer(26 + lines.length * (4 + width * 11));
	const view = new DataView(buffer);
	view.setUint16(0, lines.length, true);
	view.setUint16(18, lines.length, true);
	view.setUint16(20, width, true);
	let offset = 26;
	for (const [index, text] of lines.entries()) {
		view.setUint16(offset, index, true);
		view.setUint16(offset + 2, width, true);
		offset += 4;
		for (const character of text) {
			view.setUint32(offset, character.codePointAt(0)!, true);
			view.setUint8(offset + 4, 17);
			view.setUint8(offset + 7, 34);
			view.setUint8(offset + 10, 3);
			offset += 11;
		}
	}
	return buffer;
}
