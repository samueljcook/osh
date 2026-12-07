import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import type * as Fiber from "effect/Fiber";
import * as FiberHandle from "effect/FiberHandle";
import * as RcRef from "effect/RcRef";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";

export { MAX_TIMER_MILLIS } from "primitives-ts/__internal";

function defaultCleanupErrorHandler(cause: unknown): void {
	console.error("A Vorma cleanup failed.", cause);
}

/** Reports whether an Effect `Scope` has already closed. */
export function checkScopeClosed(scope: Scope.Scope): boolean {
	return scope.state._tag === "Closed";
}

/**
 * Registers a synchronous cleanup finalizer on `scope`, isolating any thrown
 * error through `onCleanupErrorFn`. If `scope` is already closed, the cleanup
 * runs immediately.
 */
export function addSyncFinalizer(
	scope: Scope.Closeable,
	cleanupFn: () => unknown,
	onCleanupErrorFn: (cause: unknown) => void = defaultCleanupErrorHandler,
): void {
	function runCleanup(): void {
		const outcome = Result.try(cleanupFn);
		if (Result.isFailure(outcome)) {
			onCleanupErrorFn(outcome.failure);
		}
	}
	if (scope.state._tag === "Closed") {
		runCleanup();
		return;
	}
	Effect.runSync(Scope.addFinalizer(scope, Effect.sync(runCleanup)));
}

/**
 * Closes a `Scope.Closeable`, running all synchronous finalizers synchronously
 * and letting any asynchronous finalizers complete without throwing.
 */
export function closeScope(
	scope: Scope.Closeable,
	onCleanupErrorFn: (cause: unknown) => void = defaultCleanupErrorHandler,
): void {
	const closing = Scope.closeUnsafe(scope, Exit.void);
	if (closing === undefined) {
		return;
	}
	Effect.runCallback(closing, {
		onExit: (exit) => {
			if (Exit.isFailure(exit) && !Cause.hasInterruptsOnly(exit.cause)) {
				onCleanupErrorFn(Cause.squash(exit.cause));
			}
		},
	});
}

/** Converts an `Effect<Exit<A, E>>` (such as `Deferred.await`) back into `Effect<A, E>`. */
export function unwrapExitEffect<A, E, R = never>(
	effect: Effect.Effect<Exit.Exit<A, E>, never, R>,
): Effect.Effect<A, E, R> {
	return Effect.flatMap(effect, (exit) => {
		return Exit.match(exit, {
			onSuccess: Effect.succeed,
			onFailure: Effect.failCause,
		});
	});
}

/** Converts a `Deferred<Exit<A, E>>` into an interruptible `Effect<A, E>`. */
export function awaitExitDeferred<A, E>(
	deferred: Deferred.Deferred<Exit.Exit<A, E>>,
): Effect.Effect<A, E> {
	return unwrapExitEffect(Deferred.await(deferred));
}

/** An application resource ends when its last holder releases it or its owner closes. */
export function createRetainedResource(input: {
	readonly owner: Scope.Closeable;
	readonly dispose: () => void;
}) {
	const lifetime = Scope.forkUnsafe(input.owner, "sequential");
	const shared = Effect.runSync(
		Scope.provide(
			RcRef.make({
				acquire: Effect.addFinalizer(() => {
					return Effect.andThen(
						Scope.close(lifetime, Exit.void),
						Effect.sync(input.dispose),
					);
				}),
			}),
			lifetime,
		),
	);

	function retain(): (() => void) | undefined {
		if (lifetime.state._tag === "Closed") {
			return undefined;
		}
		const lease = Scope.makeUnsafe("sequential");
		Effect.runSync(Scope.provide(RcRef.get(shared), lease));
		return () => {
			closeScope(lease);
		};
	}
	return {
		retain,
		close: () => {
			closeScope(lifetime);
		},
	};
}

/** A reusable single-slot Effect timer backed by `FiberHandle` and `Clock.sleep`. */
export type ClientTimerHandle = {
	readonly schedule: (delayMillis: number, onFire: () => void) => void;
	readonly cancel: () => void;
	readonly checkPending: () => boolean;
};

/** Effect v4 structured concurrency runtime owned by one Vorma client instance. */
export type ClientRuntime = {
	readonly getServices: () => Context.Context<never>;
	readonly provideServices: <A, E, R>(
		effect: Effect.Effect<A, E, R>,
	) => Effect.Effect<A, E>;
	readonly runSync: <A, E>(effect: Effect.Effect<A, E, any>) => A;
	readonly runFork: <A, E>(
		effect: Effect.Effect<A, E, any>,
	) => Fiber.Fiber<A, E>;
	readonly runCallback: <A, E>(
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	) => () => void;
	/**
	 * Forks an Effect fiber tied to `ownerScope`. Closing `ownerScope`
	 * interrupts the fiber synchronously.
	 */
	readonly forkInScope: <A, E>(
		ownerScope: Scope.Closeable,
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	) => Fiber.Fiber<A, E> | undefined;
	readonly currentTimeMillis: () => number;
	readonly createTimerHandle: (ownerScope?: Scope.Scope) => ClientTimerHandle;
	readonly scheduleRevalidationDebounce: (
		delayMillis: number,
		onFire: () => void,
	) => void;
	readonly cancelRevalidationDebounce: () => void;
	readonly checkRevalidationDebouncePending: () => boolean;
	readonly runRevalidationFiber: (
		effect: Effect.Effect<void, never, any>,
	) => void;
	readonly cancelRevalidationFiber: () => void;
	readonly close: () => void;
};

export function createClientRuntime(
	scope: Scope.Closeable,
	getServices: () => Context.Context<never>,
): ClientRuntime {
	function runSync<A, E>(effect: Effect.Effect<A, E, any>): A {
		return Effect.runSyncWith(getServices())(
			effect as Effect.Effect<A, E, never>,
		);
	}

	function runFork<A, E>(
		effect: Effect.Effect<A, E, any>,
	): Fiber.Fiber<A, E> {
		return Effect.runForkWith(getServices())(
			effect as Effect.Effect<A, E, never>,
		);
	}

	function runCallback<A, E>(
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	): () => void {
		return Effect.runCallbackWith(getServices())(
			effect as Effect.Effect<A, E, never>,
			options?.onExit === undefined
				? undefined
				: { onExit: options.onExit },
		);
	}

	function provideServices<A, E, R>(
		effect: Effect.Effect<A, E, R>,
	): Effect.Effect<A, E> {
		return Effect.suspend(() => {
			return Effect.provideContext(
				effect as Effect.Effect<A, E, never>,
				getServices(),
			);
		});
	}

	function forkInScope<A, E>(
		ownerScope: Scope.Closeable,
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	): Fiber.Fiber<A, E> | undefined {
		if (ownerScope.state._tag === "Closed") {
			options?.onExit?.(Exit.interrupt());
			return undefined;
		}
		const fiber = runFork(effect);
		if (options?.onExit !== undefined) {
			fiber.addObserver(options.onExit);
		}
		addSyncFinalizer(ownerScope, () => {
			fiber.interruptUnsafe();
		});
		return fiber;
	}

	function createHandleRunner(ownerScope: Scope.Scope) {
		const handle = Effect.runSync(
			Scope.provide(ownerScope)(FiberHandle.make<void, never>()),
		);
		return {
			handle,
			run: (effect: Effect.Effect<void, never, any>) => {
				const runner = runSync(FiberHandle.runtime(handle)<never>());
				runner(provideServices(effect));
			},
		};
	}

	function createTimerHandle(
		ownerScope: Scope.Scope = scope,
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
					Effect.sleep(Duration.millis(delayMillis)).pipe(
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

	return {
		getServices,
		provideServices,
		runSync,
		runFork,
		runCallback,
		forkInScope,
		currentTimeMillis: () =>
			Context.get(getServices(), Clock.Clock).currentTimeMillisUnsafe(),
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
		close: () => {
			revalidationDebounce.cancel();
			closeScope(scope);
		},
	};
}
