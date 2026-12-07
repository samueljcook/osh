import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import { createObservableValue } from "../../observable-values/index.ts";

/** A source reports its active registration count and synchronous changes. */
export type ActivitySource = {
	/** Returns the current count. */
	readonly getActiveCount: () => number;
	/** Subscribes to future count changes and returns an independent remover. */
	readonly subscribe: (listener: () => void) => () => void;
};

/** A tracker counts Effect work independently of any indicator's lifetime or timing. */
export type ActivityTracker = ActivitySource & {
	/**
	 * Tracks an Effect until it succeeds, fails, or is interrupted, without
	 * altering its outcome.
	 */
	readonly track: <A, E, R>(
		effect: Effect.Effect<A, E, R>,
	) => Effect.Effect<A, E, R>;
	/**
	 * Registers one active count tied to the surrounding `Scope`, decrementing
	 * automatically when that scope closes.
	 */
	readonly scoped: Effect.Effect<void, never, Scope.Scope>;
};

/**
 * Creates an idle tracker without timers or global state. Every tracked Effect
 * or scoped lease counts independently. Listener failures are routed to
 * `onListenerErrorFn` synchronously.
 */
export function createActivityTracker(input: {
	readonly onListenerErrorFn: (cause: unknown) => void;
}): ActivityTracker {
	const count = createObservableValue({
		initialValue: 0,
		compareValuesForEqualityFn: ({ left, right }) => left === right,
		onListenerErrorFn: input.onListenerErrorFn,
	});

	const increment = Effect.sync(() => {
		count.updateValue((value) => value + 1);
	});
	const decrement = Effect.sync(() => {
		count.updateValue((value) => Math.max(0, value - 1));
	});

	return {
		getActiveCount: count.getValue,
		subscribe: (listener) => {
			return count.subscribe(() => {
				const called = Result.try(listener);
				if (Result.isFailure(called)) {
					input.onListenerErrorFn(called.failure);
				}
			});
		},
		track: <A, E, R>(effect: Effect.Effect<A, E, R>) => {
			return Effect.acquireUseRelease(
				increment,
				() => effect,
				() => decrement,
			);
		},
		scoped: Effect.acquireRelease(increment, () => decrement),
	};
}
