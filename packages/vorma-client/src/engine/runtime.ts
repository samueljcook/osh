import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import type * as Fiber from "effect/Fiber";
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
}): { readonly retain: () => (() => void) | undefined } {
	let state:
		| { readonly kind: "idle" }
		| { readonly kind: "active"; count: number }
		| { readonly kind: "disposed" } = { kind: "idle" };

	function disposeOnce(): void {
		if (state.kind === "disposed") {
			return;
		}
		state = { kind: "disposed" };
		input.dispose();
	}

	addSyncFinalizer(input.owner, disposeOnce);

	function retain(): (() => void) | undefined {
		if (state.kind === "disposed") {
			return undefined;
		}
		if (state.kind === "idle") {
			state = { kind: "active", count: 1 };
		} else {
			state.count += 1;
		}
		let released = false;
		return () => {
			if (released) {
				return;
			}
			released = true;
			if (state.kind !== "active") {
				return;
			}
			state.count -= 1;
			if (state.count === 0) {
				disposeOnce();
			}
		};
	}

	return { retain };
}

/** A reusable single-slot Effect timer backed by `Clock.sleep`. */
export type ClientTimerHandle = {
	readonly schedule: (delayMillis: number, onFire: () => void) => void;
	readonly cancel: () => void;
	readonly checkPending: () => boolean;
};

/** Effect v4 structured concurrency runtime owned by one Vorma client instance. */
export type ClientRuntime = {
	readonly provideServices: <A, E, R>(
		effect: Effect.Effect<A, E, R>,
	) => Effect.Effect<A, E>;
	readonly runCallback: <A, E>(
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	) => () => void;
	/**
	 * Forks an Effect fiber tied to `ownerScope`. Closing `ownerScope`
	 * interrupts any still-live fibers synchronously, and completed fibers
	 * detach automatically without retaining scope finalizers.
	 */
	readonly forkInScope: <A, E>(
		ownerScope: Scope.Closeable,
		effect: Effect.Effect<A, E, any>,
		options?: { readonly onExit?: (exit: Exit.Exit<A, E>) => void },
	) => Fiber.Fiber<A, E> | undefined;
	readonly monotonicTimeMillis: () => number;
	readonly createTimerHandle: (
		ownerScope?: Scope.Closeable,
	) => ClientTimerHandle;
};

export function createClientRuntime(
	scope: Scope.Closeable,
	getServices: () => Context.Context<never>,
): ClientRuntime {
	const liveFibersByScope = new WeakMap<
		Scope.Closeable,
		Set<Fiber.Fiber<any, any>>
	>();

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
		let liveFibers = liveFibersByScope.get(ownerScope);
		if (liveFibers === undefined) {
			liveFibers = new Set();
			liveFibersByScope.set(ownerScope, liveFibers);
			const tracked = liveFibers;
			addSyncFinalizer(ownerScope, () => {
				const snapshot = Array.from(tracked);
				tracked.clear();
				for (const live of snapshot) {
					live.interruptUnsafe();
				}
			});
		}
		const fiber = Effect.runForkWith(getServices())(
			effect as Effect.Effect<A, E, never>,
		);
		const tracked = liveFibers;
		tracked.add(fiber);
		fiber.addObserver((exit) => {
			tracked.delete(fiber);
			options?.onExit?.(exit);
		});
		return fiber;
	}

	function createTimerHandle(
		ownerScope: Scope.Closeable = scope,
	): ClientTimerHandle {
		type TimerSlot =
			| { readonly kind: "idle" }
			| {
					readonly kind: "scheduled";
					readonly fiber: Fiber.Fiber<void, never>;
			  };
		let slot: TimerSlot = { kind: "idle" };

		function cancel(): void {
			if (slot.kind !== "scheduled") {
				return;
			}
			const previous = slot.fiber;
			slot = { kind: "idle" };
			previous.interruptUnsafe();
		}

		return {
			schedule: (delayMillis, onFire) => {
				cancel();
				let currentSlot: TimerSlot | undefined;
				const fiber = forkInScope(
					ownerScope,
					Effect.sleep(Duration.millis(delayMillis)).pipe(
						Effect.andThen(
							Effect.sync(() => {
								if (slot !== currentSlot) {
									return;
								}
								slot = { kind: "idle" };
								onFire();
							}),
						),
					),
					{
						onExit: () => {
							if (slot === currentSlot) {
								slot = { kind: "idle" };
							}
						},
					},
				);
				if (fiber !== undefined) {
					currentSlot = { kind: "scheduled", fiber };
					slot = currentSlot;
				}
			},
			cancel,
			checkPending: () => slot.kind === "scheduled",
		};
	}

	return {
		provideServices,
		runCallback,
		forkInScope,
		monotonicTimeMillis: () => {
			const clock = Context.get(getServices(), Clock.Clock);
			return Duration.toMillis(
				Duration.nanos(clock.monotonicTimeNanosUnsafe()),
			);
		},
		createTimerHandle,
	};
}
