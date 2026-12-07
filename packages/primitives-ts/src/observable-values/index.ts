import * as Result from "effect/Result";

/** A published change retains the values supplied to the observable value. */
export type ObservableValueChange<Value> = {
	/** New value that triggered the notification. */
	readonly value: Value;
	/** Prior value before the write. */
	readonly previousValue: Value;
};

/** A value with synchronous writes and ordered change notifications. */
export type ObservableValue<Value> = {
	/** Returns the latest stored value synchronously. */
	readonly getValue: () => Value;
	/** Replaces the stored value and notifies listeners when the equality comparator reports a change. */
	readonly setValue: (value: Value) => void;
	/** Computes a replacement value from the latest stored value and writes it. */
	readonly updateValue: (updateFn: (value: Value) => Value) => void;
	/**
	 * Subscribes to future changes without an initial notification and returns an
	 * idempotent remover. Each registration is independent. Listeners added after
	 * a write do not receive that write; removal prevents pending delivery.
	 */
	readonly subscribe: (
		listener: (change: ObservableValueChange<Value>) => void,
	) => () => void;
};

/**
 * Creates an observable value without notifying listeners. Equal writes retain the
 * existing value. Reentrant writes update the value immediately and queue their
 * notifications after the change being delivered. Listeners and error reporting
 * are synchronous; comparator and update-function exceptions propagate.
 * Values retain their identity without cloning or freezing. A reentrant write
 * can make `getValue()` newer than the notification that a listener receives.
 * Listener failures go to `onListenerErrorFn` while other listeners continue.
 * If error reporting throws, queued notifications finish before an
 * `AggregateError` reports those failures. Comparators must be pure.
 */
export function createObservableValue<Value>(input: {
	readonly initialValue: Value;
	readonly compareValuesForEqualityFn: (values: {
		readonly left: Value;
		readonly right: Value;
	}) => boolean;
	readonly onListenerErrorFn: (cause: unknown) => void;
}): ObservableValue<Value> {
	type Registration = {
		state:
			| {
					readonly kind: "subscribed";
					readonly listener: (
						change: ObservableValueChange<Value>,
					) => void;
			  }
			| { readonly kind: "removed" };
	};
	type Notification = {
		next: Notification | undefined;
		readonly change: ObservableValueChange<Value>;
		readonly listeners: ReadonlyArray<Registration>;
	};
	type DeliveryState =
		| { readonly kind: "idle" }
		| {
				readonly kind: "notifying";
				tail: Notification;
		  };
	const { compareValuesForEqualityFn, onListenerErrorFn } = input;
	let current = input.initialValue;
	const listeners = new Set<Registration>();
	let delivery: DeliveryState = { kind: "idle" };

	function setValue(value: Value): void {
		if (compareValuesForEqualityFn({ left: current, right: value })) {
			return;
		}
		const change = Object.freeze({ value, previousValue: current });
		current = value;
		const notification: Notification = {
			next: undefined,
			change,
			listeners: [...listeners],
		};
		if (delivery.kind === "notifying") {
			delivery.tail.next = notification;
			delivery.tail = notification;
			return;
		}
		delivery = { kind: "notifying", tail: notification };
		const reportingErrors: Array<unknown> = [];
		let next: Notification | undefined = notification;
		while (next !== undefined) {
			const currentNotification: Notification = next;
			for (const registration of currentNotification.listeners) {
				if (registration.state.kind === "removed") {
					continue;
				}
				const { listener } = registration.state;
				const result = Result.try(() =>
					listener(currentNotification.change),
				);
				if (Result.isFailure(result)) {
					const reported = Result.try(() =>
						onListenerErrorFn(result.failure),
					);
					if (Result.isFailure(reported)) {
						reportingErrors.push(reported.failure);
					}
				}
			}
			next = currentNotification.next;
			currentNotification.next = undefined;
		}
		delivery = { kind: "idle" };
		if (reportingErrors.length > 0) {
			throw new AggregateError(
				reportingErrors,
				"The observable-value listener error handler failed.",
			);
		}
	}

	return {
		getValue: () => current,
		setValue,
		updateValue: (updateFn) => setValue(updateFn(current)),
		subscribe: (listener) => {
			const registration: Registration = {
				state: { kind: "subscribed", listener },
			};
			listeners.add(registration);
			return () => {
				registration.state = { kind: "removed" };
				listeners.delete(registration);
			};
		},
	};
}
