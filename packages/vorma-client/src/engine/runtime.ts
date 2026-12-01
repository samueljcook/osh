import * as Clock from "effect/Clock";
import * as Deferred from "effect/Deferred";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as FiberHandle from "effect/FiberHandle";
import * as FiberMap from "effect/FiberMap";
import * as Scope from "effect/Scope";
import {
	callWithResult,
	createErrorResult,
	createSuccessResult,
	type Result,
} from "primitives-ts/results";

/*
Selective Effect v4 core runtime for `@vorma/client`. Imports only core
concurrency, clock, and lifetime submodules (`Clock`, `Deferred`, `Duration`,
`Effect`, `Exit`, `FiberHandle`, `FiberMap`, `Scope`) so `effect/Schema` and
`effect/Stream` stay outside the browser bundle.
*/

export const MAX_TIMER_MILLIS = 2_147_483_647;

/**
 * Synchronous scope backed by an Effect v4 `Scope.Closeable` and an
 * `AbortController` for DOM and Fetch cancellation. Cleanups run synchronously
 * in reverse registration order when `dispose()` is called or the parent closes.
 */
export type ClientScope = {
	readonly signal: AbortSignal;
	readonly effectScope: Scope.Closeable;
	readonly addCleanup: <ReturnValue>(
		cleanup: (() => ReturnValue) &
			(Extract<ReturnValue, PromiseLike<unknown>> extends never
				? unknown
				: never),
	) => () => void;
	readonly createChild: () => ClientScope;
	readonly dispose: () => void;
};

export function createClientScope(input: {
	readonly parent?: ClientScope;
	readonly onCleanupErrorFn: (cause: unknown) => void;
}): ClientScope {
	const controller = new AbortController();
	const effectScope =
		input.parent === undefined
			? Scope.makeUnsafe("sequential")
			: Scope.forkUnsafe(input.parent.effectScope, "sequential");
	type ScopeState =
		| {
				readonly kind: "open";
				readonly cleanups: Map<symbol, () => void>;
				detachFromParent: (() => void) | undefined;
		  }
		| { readonly kind: "disposed" };
	let state: ScopeState = {
		kind: "open",
		cleanups: new Map(),
		detachFromParent: undefined,
	};

	function runCleanupSafely(cleanup: () => void): void {
		const result = callWithResult(cleanup);
		if (result.kind === "error") {
			input.onCleanupErrorFn(result.error);
		}
	}

	function dispose(): void {
		if (state.kind === "disposed") {
			return;
		}
		const previous = state;
		state = { kind: "disposed" };
		previous.detachFromParent?.();
		controller.abort();
		const pending = Array.from(previous.cleanups.values());
		previous.cleanups.clear();
		for (let index = pending.length - 1; index >= 0; index -= 1) {
			const cleanup = pending[index];
			if (cleanup !== undefined) {
				runCleanupSafely(cleanup);
			}
		}
		const closing = Scope.closeUnsafe(effectScope, Exit.void);
		if (closing !== undefined) {
			Effect.runFork(closing);
		}
	}

	const scope: ClientScope = {
		signal: controller.signal,
		effectScope,
		addCleanup: (cleanup) => {
			if (state.kind === "disposed") {
				runCleanupSafely(cleanup);
				return () => undefined;
			}
			const { cleanups } = state;
			const key = Symbol();
			cleanups.set(key, cleanup);
			return () => {
				cleanups.delete(key);
			};
		},
		createChild: () => {
			return createClientScope({
				parent: scope,
				onCleanupErrorFn: input.onCleanupErrorFn,
			});
		},
		dispose,
	};

	if (input.parent !== undefined) {
		if (input.parent.signal.aborted) {
			dispose();
		} else {
			state.detachFromParent = input.parent.addCleanup(dispose);
		}
	}
	return scope;
}

/** A reusable single-slot Effect timer backed by `FiberHandle` and `Clock.sleep`. */
export type ClientTimerHandle = {
	readonly schedule: (delayMillis: number, onFire: () => void) => void;
	readonly cancel: () => void;
	readonly checkPending: () => boolean;
};

/** Effect v4 structured concurrency handles and clock owned by one Vorma client instance. */
export type ClientRuntime = {
	readonly scope: Scope.Closeable;
	readonly currentTimeMillis: () => number;
	readonly createTimerHandle: (
		ownerScope?: Scope.Closeable,
	) => ClientTimerHandle;
	readonly scheduleRevalidationDebounce: (
		delayMillis: number,
		onFire: () => void,
	) => void;
	readonly cancelRevalidationDebounce: () => void;
	readonly checkRevalidationDebouncePending: () => boolean;
	readonly runRevalidationFiber: (
		effect: Effect.Effect<void, never, never>,
	) => void;
	readonly cancelRevalidationFiber: () => void;
	readonly runDevUpdateFiber: (
		effect: Effect.Effect<void, never, never>,
	) => void;
	readonly scheduleRetentionExpiry: (input: {
		readonly key: string;
		readonly delayMillis: number;
		readonly onExpire: () => void;
	}) => void;
	readonly cancelRetentionExpiry: (key: string) => void;
	readonly clearRetentionExpiries: () => void;
	readonly close: () => void;
};

/**
 * Sleeps for `delayMillis` through Effect's active `Clock`, chunking waits
 * above the 32-bit browser timer limit. A zero delay still yields through
 * `Clock.sleep(Duration.zero)` so zero-delay work indicators and tests behave
 * deterministically.
 */
function sleepMillis(delayMillis: number): Effect.Effect<void> {
	if (delayMillis <= 0) {
		return Effect.sleep(Duration.zero);
	}
	return Effect.gen(function* () {
		let remaining = delayMillis;
		while (remaining > 0) {
			const step = Math.min(remaining, MAX_TIMER_MILLIS);
			yield* Effect.sleep(Duration.millis(step));
			remaining -= step;
		}
	});
}

export function createClientRuntime(
	scope: Scope.Closeable,
	clock?: Clock.Clock,
): ClientRuntime {
	function provideClock<Value, Error, Requirements>(
		effect: Effect.Effect<Value, Error, Requirements>,
	): Effect.Effect<Value, Error, Exclude<Requirements, Clock.Clock>> {
		return (
			clock === undefined
				? effect
				: Effect.provideService(effect, Clock.Clock, clock)
		) as Effect.Effect<Value, Error, Exclude<Requirements, Clock.Clock>>;
	}

	function runFork(effect: Effect.Effect<void, never, never>): void {
		Effect.runFork(provideClock(effect));
	}

	function createHandleRunner(ownerScope: Scope.Closeable) {
		const handle = Effect.runSync(
			Scope.provide(ownerScope)(FiberHandle.make<void, never>()),
		);
		const run = Effect.runSync(
			provideClock(FiberHandle.runtime(handle)<never>()),
		);
		return { handle, run };
	}

	function createTimerHandle(
		ownerScope: Scope.Closeable = scope,
	): ClientTimerHandle {
		const { handle, run } = createHandleRunner(ownerScope);
		let pending = false;
		let token = 0;

		return {
			schedule: (delayMillis, onFire) => {
				token += 1;
				const currentToken = token;
				pending = true;
				run(
					sleepMillis(delayMillis).pipe(
						Effect.andThen(
							Effect.sync(() => {
								if (token !== currentToken) {
									return;
								}
								pending = false;
								onFire();
							}),
						),
						Effect.onInterrupt(() => {
							return Effect.sync(() => {
								if (token === currentToken) {
									pending = false;
								}
							});
						}),
					),
				);
			},
			cancel: () => {
				token += 1;
				pending = false;
				runFork(FiberHandle.clear(handle));
			},
			checkPending: () => pending,
		};
	}

	const revalidationDebounce = createTimerHandle(scope);
	const revalidationWork = createHandleRunner(scope);
	const devUpdate = createHandleRunner(scope);
	const retentionExpiryMap = Effect.runSync(
		Scope.provide(scope)(FiberMap.make<string, void, never>()),
	);
	const runRetentionExpiry = Effect.runSync(
		provideClock(FiberMap.runtime(retentionExpiryMap)<never>()),
	);

	return {
		scope,
		currentTimeMillis: () =>
			clock === undefined ? Date.now() : clock.currentTimeMillisUnsafe(),
		createTimerHandle,
		scheduleRevalidationDebounce: revalidationDebounce.schedule,
		cancelRevalidationDebounce: revalidationDebounce.cancel,
		checkRevalidationDebouncePending: revalidationDebounce.checkPending,
		runRevalidationFiber: (effect) => {
			revalidationWork.run(effect);
		},
		cancelRevalidationFiber: () => {
			runFork(FiberHandle.clear(revalidationWork.handle));
		},
		runDevUpdateFiber: (effect) => {
			devUpdate.run(effect);
		},
		scheduleRetentionExpiry: ({ key, delayMillis, onExpire }) => {
			runRetentionExpiry(
				key,
				sleepMillis(delayMillis).pipe(
					Effect.andThen(Effect.sync(onExpire)),
				),
			);
		},
		cancelRetentionExpiry: (key) => {
			runFork(FiberMap.remove(retentionExpiryMap, key));
		},
		clearRetentionExpiries: () => {
			runFork(FiberMap.clear(retentionExpiryMap));
		},
		close: () => {
			revalidationDebounce.cancel();
			const closing = Scope.closeUnsafe(scope, Exit.void);
			if (closing !== undefined) {
				runFork(closing);
			}
		},
	};
}

/** One-shot async coordination cell built on Effect `Deferred`. */
export type ClientDeferred<Value> = {
	readonly promise: Promise<Value>;
	readonly succeed: (value: Value) => void;
	readonly checkDone: () => boolean;
};

export function createClientDeferred<Value>(): ClientDeferred<Value> {
	const deferred = Deferred.makeUnsafe<Value>();
	return {
		promise: Effect.runPromise(Deferred.await(deferred)),
		succeed: (value) => {
			Deferred.doneUnsafe(deferred, Effect.succeed(value));
		},
		checkDone: () => Deferred.isDoneUnsafe(deferred),
	};
}

/** Cancellation preserves the signal's reason; operation failure preserves its cause. */
export type AbortableOperationError =
	| { readonly kind: "aborted"; readonly reason: unknown }
	| { readonly kind: "failed"; readonly cause: unknown };

/**
 * Runs an operation and settles with its result or abort notification. The
 * first observed completion wins, and late rejections remain handled.
 */
export function awaitWithAbort<Value>(input: {
	readonly signal: AbortSignal;
	readonly operationFn: (signal: AbortSignal) => Value;
}): Promise<Result<Awaited<Value>, AbortableOperationError>> {
	const { signal, operationFn } = input;
	if (signal.aborted) {
		return Promise.resolve(
			createErrorResult({ kind: "aborted", reason: signal.reason }),
		);
	}
	return new Promise((resolve) => {
		type OperationResult = Result<Awaited<Value>, AbortableOperationError>;
		let state:
			| {
					readonly kind: "waiting";
					readonly resolve: (result: OperationResult) => void;
			  }
			| { readonly kind: "settled" } = { kind: "waiting", resolve };
		function settle(result: OperationResult): void {
			if (state.kind === "settled") {
				return;
			}
			const waiting = state;
			state = { kind: "settled" };
			signal.removeEventListener("abort", handleAbort);
			waiting.resolve(result);
		}
		function handleAbort(): void {
			settle(
				createErrorResult({ kind: "aborted", reason: signal.reason }),
			);
		}
		signal.addEventListener("abort", handleAbort, { once: true });
		const started = callWithResult(() => operationFn(signal));
		if (started.kind === "error") {
			settle(createErrorResult({ kind: "failed", cause: started.error }));
			return;
		}
		void Promise.resolve(started.value).then(
			(value) => settle(createSuccessResult(value)),
			(cause: unknown) =>
				settle(createErrorResult({ kind: "failed", cause })),
		);
	});
}

export type SharedResourceHold =
	| { readonly kind: "held"; readonly release: () => void }
	| {
			readonly kind: "not-held";
			readonly reason: "disposed" | "ended-without-disposal";
	  };

/** Reference-counted shared resource handle with explicit lifecycle states. */
export type SharedResourceHandle = {
	readonly hold: () => SharedResourceHold;
	readonly endWithoutDisposal: () => void;
};

/**
 * Creates a reference-counted shared resource starting with the creator's hold.
 * Releasing the final hold transitions to `disposed` and runs `disposeFn` once.
 */
export function createSharedHold<DisposeReturnValue>(input: {
	readonly disposeFn: (() => DisposeReturnValue) &
		(Extract<DisposeReturnValue, PromiseLike<unknown>> extends never
			? unknown
			: never);
}): {
	readonly resource: SharedResourceHandle;
	readonly releaseCreatorHold: () => void;
} {
	type HoldState =
		| { readonly kind: "held"; readonly holdCount: number }
		| { readonly kind: "disposed" }
		| { readonly kind: "ended-without-disposal" };
	let state: HoldState = { kind: "held", holdCount: 1 };

	function releaseOneHold(): void {
		if (state.kind !== "held") {
			return;
		}
		if (state.holdCount > 1) {
			state = { kind: "held", holdCount: state.holdCount - 1 };
			return;
		}
		state = { kind: "disposed" };
		input.disposeFn();
	}

	function createRelease(): () => void {
		let ownership: "holding" | "released" = "holding";
		return () => {
			if (ownership === "released") {
				return;
			}
			ownership = "released";
			releaseOneHold();
		};
	}

	return {
		resource: {
			hold: () => {
				if (state.kind !== "held") {
					return { kind: "not-held", reason: state.kind };
				}
				state = { kind: "held", holdCount: state.holdCount + 1 };
				return { kind: "held", release: createRelease() };
			},
			endWithoutDisposal: () => {
				if (state.kind === "held") {
					state = { kind: "ended-without-disposal" };
				}
			},
		},
		releaseCreatorHold: createRelease(),
	};
}
