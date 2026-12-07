import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import type { RawTarget } from "../protocol/generated-types.ts";
import type { ClientCtx } from "./ctx.ts";
import { NavError } from "./errors.ts";
import { startNav } from "./nav.ts";
import { addSyncFinalizer, closeScope, MAX_TIMER_MILLIS } from "./runtime.ts";
import { getCoreState } from "./state.ts";
import { resolveTargetHref } from "./targets.ts";
import type { NavResult, SyncUrlOptions } from "./types.ts";

function checkEquivalentHref(ctx: ClientCtx, href: string): boolean {
	const state = getCoreState(ctx);
	return state.frame?.href === href || state.nav?.href === href;
}

type PendingSync = {
	readonly href: string;
	readonly settled: Deferred.Deferred<
		Exit.Exit<NavResult, NavError> | undefined
	>;
	readonly cancel: () => void;
};

/**
 * Keeps the browser URL synchronized with `options.targets` on `ctx`. Any
 * navigation from another source (including Back and Forward) cancels a pending
 * debounced target without stopping the synchronization stream, and a newer
 * emission supersedes any earlier pending target.
 */
export function syncUrlOnCtx<E, R>(
	ctx: ClientCtx,
	options: SyncUrlOptions<E, R>,
): Effect.Effect<void, E | NavError, R> {
	const rawDebounceMillis = options.debounceMillis;
	if (
		rawDebounceMillis !== undefined &&
		(!Number.isFinite(rawDebounceMillis) ||
			rawDebounceMillis < 0 ||
			rawDebounceMillis > MAX_TIMER_MILLIS)
	) {
		const msg =
			"The URL synchronization debounce delay must be a finite number between 0 and 2,147,483,647 milliseconds.";
		return Effect.fail(
			new NavError({ stage: "target", msg, cause: new Error(msg) }),
		);
	}
	const debounceMillis = rawDebounceMillis ?? 0;

	return Effect.suspend(() => {
		const syncScope = Scope.forkUnsafe(ctx.scope, "sequential");
		const timer = ctx.runtime.createTimerHandle(syncScope);
		let active: PendingSync | undefined;
		let navigating = false;

		function cancelPending(): void {
			timer.cancel();
			if (active !== undefined) {
				const previous = active;
				active = undefined;
				previous.cancel();
			}
		}

		function handleExternalNavStart(): void {
			if (!navigating) {
				cancelPending();
			}
		}

		function dispatchNav(
			href: string,
		): Effect.Effect<NavResult, NavError> | undefined {
			if (
				getCoreState(ctx).lifecycle !== "ready" ||
				checkEquivalentHref(ctx, href)
			) {
				return undefined;
			}
			navigating = true;
			try {
				return startNav(ctx, {
					href,
					replace: options.replace ?? true,
					historyState: undefined,
					scrollToTop: options.scrollToTop ?? false,
					scrollToHash: options.scrollToHash ?? false,
					skipWorkIndicator: options.skipWorkIndicator === true,
					source: "navigate",
					read: "shared",
				});
			} finally {
				navigating = false;
			}
		}

		function scheduleHref(href: string): void {
			if (checkEquivalentHref(ctx, href)) {
				cancelPending();
				return;
			}
			if (active?.href === href) {
				return;
			}
			cancelPending();

			let settled = false;
			const deferred = Deferred.makeUnsafe<
				Exit.Exit<NavResult, NavError> | undefined
			>();

			function finish(
				exit: Exit.Exit<NavResult, NavError> | undefined,
			): void {
				if (settled) {
					return;
				}
				settled = true;
				if (active === entry) {
					active = undefined;
				}
				Deferred.doneUnsafe(deferred, Effect.succeed(exit));
			}

			const entry: PendingSync = {
				href,
				settled: deferred,
				cancel: () => finish(undefined),
			};
			active = entry;

			function fire(): void {
				if (settled || active !== entry) {
					return;
				}
				const navEffect = dispatchNav(href);
				if (navEffect === undefined) {
					finish(undefined);
					return;
				}
				ctx.runtime.runCallback(navEffect, { onExit: finish });
			}

			if (debounceMillis > 0) {
				timer.schedule(debounceMillis, fire);
			} else {
				fire();
			}
		}

		return Effect.acquireUseRelease(
			Effect.sync(() => {
				ctx.navStartListeners.add(handleExternalNavStart);
				addSyncFinalizer(syncScope, cancelPending);
			}),
			() => {
				return Stream.runForEach(options.targets, (target) => {
					return Effect.suspend((): Effect.Effect<void, NavError> => {
						const resolved = resolveTargetHref(target as RawTarget);
						if (Result.isFailure(resolved)) {
							return Effect.fail(
								new NavError({
									stage: "target",
									msg: resolved.failure,
									cause: new Error(resolved.failure),
								}),
							);
						}
						const parsed = Result.try(
							() =>
								new URL(resolved.success, window.location.href),
						);
						if (Result.isFailure(parsed)) {
							const msg = `The href ${JSON.stringify(resolved.success)} is not a URL.`;
							return Effect.fail(
								new NavError({
									stage: "target",
									msg,
									cause: parsed.failure,
								}),
							);
						}
						scheduleHref(parsed.success.href);
						return Effect.void;
					});
				}).pipe(
					Effect.andThen(
						Effect.suspend((): Effect.Effect<void, NavError> => {
							const pending = active;
							if (pending === undefined) {
								return Effect.void;
							}
							return Effect.flatMap(
								Deferred.await(pending.settled),
								(exit) => {
									if (
										exit !== undefined &&
										Exit.isFailure(exit) &&
										!Cause.hasInterruptsOnly(exit.cause)
									) {
										return Effect.failCause(exit.cause);
									}
									return Effect.void;
								},
							);
						}),
					),
				);
			},
			() => {
				return Effect.sync(() => {
					cancelPending();
					ctx.navStartListeners.delete(handleExternalNavStart);
					closeScope(syncScope);
				});
			},
		);
	});
}
