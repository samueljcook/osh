import { callWithResult } from "primitives-ts/results";

/** A state change reported to a synchronous store subscriber. */
export type SyncStoreChange<Value> = {
	readonly value: Value;
	readonly previousValue: Value;
};

/**
 * Synchronous boundary store for browser UI frameworks (`useSyncExternalStore`)
 * and DOM event handlers. Updates compare values synchronously, snapshot active
 * listeners before notifying them, and isolate listener exceptions.
 */
export type SyncStore<Value> = {
	readonly getValue: () => Value;
	readonly setValue: (nextValue: Value) => void;
	readonly subscribe: (
		listener: (change: SyncStoreChange<Value>) => void,
	) => () => void;
};

export function createSyncStore<Value>(input: {
	readonly initialValue: Value;
	readonly compareValuesForEqualityFn?: (pair: {
		readonly left: Value;
		readonly right: Value;
	}) => boolean;
	readonly onListenerErrorFn?: (cause: unknown) => void;
}): SyncStore<Value> {
	let current = input.initialValue;
	let version = 0;
	const listeners = new Set<(change: SyncStoreChange<Value>) => void>();
	const compare =
		input.compareValuesForEqualityFn ??
		(({ left, right }) => Object.is(left, right));

	return {
		getValue: () => current,
		setValue: (nextValue) => {
			if (compare({ left: current, right: nextValue })) {
				return;
			}
			const previousValue = current;
			current = nextValue;
			const publishVersion = ++version;
			const snapshot = Array.from(listeners);
			for (const listener of snapshot) {
				if (version !== publishVersion) {
					return;
				}
				if (!listeners.has(listener)) {
					continue;
				}
				const result = callWithResult(() =>
					listener({ value: nextValue, previousValue }),
				);
				if (result.kind === "error") {
					input.onListenerErrorFn?.(result.error);
				}
			}
		},
		subscribe: (listener) => {
			listeners.add(listener);
			return () => {
				listeners.delete(listener);
			};
		},
	};
}
