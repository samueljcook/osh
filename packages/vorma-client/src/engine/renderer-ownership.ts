import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type { ClientCtx, MountRootTeardown, RendererOwnership } from "./ctx.ts";

function getRendererOwnership(ctx: ClientCtx): RendererOwnership {
	return ctx.rendererOwnership;
}

function invokeUnmount(
	unmountFn: MountRootTeardown,
):
	| { readonly kind: "sync" }
	| { readonly kind: "async"; readonly effect: Effect.Effect<void> } {
	const result = Result.try(unmountFn);
	if (Result.isFailure(result)) {
		console.error("The renderer could not unmount.", result.failure);
		return { kind: "sync" };
	}
	const value = result.success;
	if (value === undefined) {
		return { kind: "sync" };
	}
	if (Effect.isEffect(value)) {
		return {
			kind: "async",
			effect: value.pipe(
				Effect.catchCause((cause) => {
					return Effect.sync(() => {
						console.error(
							"The renderer could not unmount.",
							Cause.squash(cause),
						);
					});
				}),
				Effect.asVoid,
			),
		};
	}
	return {
		kind: "async",
		effect: Effect.tryPromise({
			try: () => value,
			catch: (cause) => cause,
		}).pipe(
			Effect.catch((cause) => {
				return Effect.sync(() => {
					console.error("The renderer could not unmount.", cause);
				});
			}),
			Effect.asVoid,
		),
	};
}

/** Mounting owns a returned root even when disposal reenters the mount callback. */
export function mountRenderer<MountTarget>(
	ctx: ClientCtx,
	target: MountTarget,
): Result.Result<void, unknown> {
	if (ctx.rendererOwnership.kind !== "unmounted") {
		return Result.fail(
			new Error("The renderer cannot mount in its ownership state."),
		);
	}
	const mounting = { kind: "mounting" } as const;
	ctx.rendererOwnership = mounting;
	const mounted = Result.try(() => ctx.renderer.mountRoot(target));
	const ownership = getRendererOwnership(ctx);
	if (ownership.kind === "closing") {
		const unmountStep = Result.isSuccess(mounted)
			? invokeUnmount(mounted.success)
			: ({ kind: "sync" } as const);
		if (unmountStep.kind === "sync") {
			const doneEffect = ownership.finishFn();
			ctx.rendererOwnership = {
				kind: "closed",
				done: Deferred.await(ownership.done),
			};
			Effect.runCallback(doneEffect, {
				onExit: () => {
					Deferred.doneUnsafe(ownership.done, Effect.void);
				},
			});
		} else {
			const tail = unmountStep.effect.pipe(
				Effect.andThen(Effect.suspend(ownership.finishFn)),
				Effect.ensuring(
					Effect.sync(() => {
						Deferred.doneUnsafe(ownership.done, Effect.void);
					}),
				),
			);
			ctx.rendererOwnership = {
				kind: "closed",
				done: Deferred.await(ownership.done),
			};
			Effect.runFork(tail);
		}
		return Result.fail(
			new Error("The client was disposed while its renderer mounted."),
		);
	}
	if (Result.isFailure(mounted)) {
		ctx.rendererOwnership = { kind: "unmounted" };
		return Result.fail(mounted.failure);
	}
	ctx.rendererOwnership = { kind: "mounted", unmountFn: mounted.success };
	return Result.succeed(undefined);
}

/**
 * Unmounts the mounted renderer (awaiting synchronous or asynchronous teardown)
 * and then executes `finishFn` so output resources stay open until departing
 * views finish unmounting.
 */
export function closeRendererEffect(
	ctx: ClientCtx,
	finishFn: () => Effect.Effect<void>,
): Effect.Effect<void> {
	return Effect.suspend(() => {
		const ownership = ctx.rendererOwnership;
		if (ownership.kind === "mounting") {
			const done = Deferred.makeUnsafe<void>();
			ctx.rendererOwnership = { kind: "closing", finishFn, done };
			return Deferred.await(done);
		}
		if (ownership.kind === "closing") {
			return Deferred.await(ownership.done);
		}
		if (ownership.kind === "closed") {
			return ownership.done;
		}
		if (ownership.kind === "unmounted") {
			const done = Deferred.makeUnsafe<void>();
			ctx.rendererOwnership = {
				kind: "closed",
				done: Deferred.await(done),
			};
			return finishFn().pipe(
				Effect.ensuring(
					Effect.sync(() => {
						Deferred.doneUnsafe(done, Effect.void);
					}),
				),
			);
		}
		const unmountStep = invokeUnmount(ownership.unmountFn);
		const done = Deferred.makeUnsafe<void>();
		ctx.rendererOwnership = {
			kind: "closed",
			done: Deferred.await(done),
		};
		if (unmountStep.kind === "sync") {
			return finishFn().pipe(
				Effect.ensuring(
					Effect.sync(() => {
						Deferred.doneUnsafe(done, Effect.void);
					}),
				),
			);
		}
		return unmountStep.effect.pipe(
			Effect.andThen(Effect.suspend(finishFn)),
			Effect.ensuring(
				Effect.sync(() => {
					Deferred.doneUnsafe(done, Effect.void);
				}),
			),
		);
	});
}
