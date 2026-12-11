import type * as Scope from "effect/Scope";
import { addSyncFinalizer } from "./runtime.ts";

/** Bounded synchronous LRU cache bound to a client `Scope`. */
export type ClientCache<Value> = {
	readonly get: (key: string) => Value | undefined;
	readonly put: (key: string, value: Value) => void;
	/** Replaces an existing key's value in place without firing `onEvictFn` (for in-place state transitions). */
	readonly replaceInPlace: (key: string, value: Value) => void;
	readonly remove: (key: string) => void;
	readonly clear: () => void;
	readonly entries: () => Array<[string, Value]>;
};

const DEFAULT_CACHE_CAPACITY = 64;

/** Creates a bounded synchronous LRU cache that evicts all entries when `owner` closes. */
export function createClientCache<Value>(input: {
	readonly owner: Scope.Closeable;
	readonly capacity?: number;
	readonly onEvictFn?: (value: Value) => void;
}): ClientCache<Value> {
	const capacity = input.capacity ?? DEFAULT_CACHE_CAPACITY;
	const entries = new Map<string, Value>();
	let closed = false;

	function clear(): void {
		if (entries.size === 0) {
			return;
		}
		const values = Array.from(entries.values());
		entries.clear();
		if (input.onEvictFn !== undefined) {
			for (const value of values) {
				input.onEvictFn(value);
			}
		}
	}

	addSyncFinalizer(input.owner, () => {
		closed = true;
		clear();
	});

	return {
		get: (key) => {
			if (closed || !entries.has(key)) {
				return undefined;
			}
			const value = entries.get(key)!;
			entries.delete(key);
			entries.set(key, value);
			return value;
		},
		put: (key, value) => {
			if (closed) {
				input.onEvictFn?.(value);
				return;
			}
			const hasPrevious = entries.has(key);
			const previous = hasPrevious ? entries.get(key) : undefined;
			if (hasPrevious) {
				entries.delete(key);
			}
			entries.set(key, value);
			if (hasPrevious) {
				input.onEvictFn?.(previous as Value);
			}
			while (entries.size > capacity) {
				const oldest = entries.entries().next();
				if (oldest.done) {
					break;
				}
				entries.delete(oldest.value[0]);
				input.onEvictFn?.(oldest.value[1]);
			}
		},
		replaceInPlace: (key, value) => {
			if (closed || !entries.has(key)) {
				return;
			}
			entries.set(key, value);
		},
		remove: (key) => {
			if (!entries.has(key)) {
				return;
			}
			const value = entries.get(key)!;
			entries.delete(key);
			input.onEvictFn?.(value);
		},
		clear,
		entries: () => {
			return closed ? [] : Array.from(entries.entries());
		},
	};
}
