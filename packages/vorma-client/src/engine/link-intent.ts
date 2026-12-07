import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import type { ClientCtx } from "./ctx.ts";
import { reportFailure } from "./events.ts";
import { holdPrefetch } from "./prefetch.ts";
import { MAX_TIMER_MILLIS } from "./runtime.ts";
import { checkNavigableOrigin } from "./targets.ts";

/*
The intent that holds a prefetch while a pointer or focus rests on a link,
or while a touch tap starts on a link, without depending on a renderer.
Pointer modality lives on `ClientCtx` (never a module global) and resets on
client disposal. Intent delay timers run through `ctx.runtime` (Effect Clock).
*/

/** Per-link prefetch intent controller bound to one client instance. */
export type LinkIntent = {
	/** Starts a prefetch hold after the delay, or 100 ms when omitted (`0` for immediate touch prefetch). */
	readonly start: (
		source: "pointer" | "focus" | "touch",
		delayMillis: number | undefined,
	) => void;
	/** Records that the pointer or focus left; a pointer leaving during touch input is ignored unless touch itself ends. */
	readonly end: (source: "pointer" | "focus" | "touch") => void;
	/** Releases pointer and touch interest when the browser cancels its gesture or scrolls. */
	readonly cancelPointer: () => void;
	/** Clears all active intent sources, cancels pending delay timers, and releases any held prefetch. */
	readonly reset: () => void;
};

export const DEFAULT_INTENT_DELAY_MILLIS = 100;

/**
 * Validates `LinkBehaviorProps.prefetchDelayMillis` against the supported
 * browser timer range (`0` through `MAX_TIMER_MILLIS`, finite).
 */
export function validatePrefetchDelayMillis(
	delayMillis: number | undefined,
): Result.Result<number, RangeError> {
	const resolved = delayMillis ?? DEFAULT_INTENT_DELAY_MILLIS;
	if (
		!Number.isFinite(resolved) ||
		resolved < 0 ||
		resolved > MAX_TIMER_MILLIS
	) {
		return Result.fail(
			new RangeError(
				`Link prefetchDelayMillis must be a finite number between 0 and ${MAX_TIMER_MILLIS.toLocaleString("en-US")} milliseconds, got ${String(resolved)}.`,
			),
		);
	}
	return Result.succeed(resolved);
}

/** Tracks whether the last pointer input was touch on `ctx`; detaches and resets when the scope closes. */
export function attachPointerModalityTracking(
	ctx: ClientCtx,
): Effect.Effect<void, never, Scope.Scope> {
	return Effect.acquireRelease(
		Effect.sync(() => {
			ctx.pointerModality = "other";
			function handleTouchStart(): void {
				ctx.pointerModality = "touch";
			}
			function handlePointerInput(event: PointerEvent): void {
				if (event.pointerType === "touch") {
					ctx.pointerModality = "touch";
				} else if (
					event.pointerType === "mouse" ||
					event.pointerType === "pen"
				) {
					ctx.pointerModality = "other";
				}
			}
			window.addEventListener("touchstart", handleTouchStart, {
				passive: true,
			});
			window.addEventListener("pointerdown", handlePointerInput);
			window.addEventListener("pointermove", handlePointerInput);
			return { handleTouchStart, handlePointerInput };
		}),
		({ handleTouchStart, handlePointerInput }) => {
			return Effect.sync(() => {
				window.removeEventListener("touchstart", handleTouchStart);
				window.removeEventListener("pointerdown", handlePointerInput);
				window.removeEventListener("pointermove", handlePointerInput);
				ctx.pointerModality = "other";
			});
		},
	).pipe(Effect.asVoid);
}

/** One link's prefetch intent bound to `ctx`. `getHref` reads the link's current href at the moment that the hold starts. */
export function createLinkIntent(input: {
	readonly ctx: ClientCtx;
	readonly getHref: () => string | undefined;
}): LinkIntent {
	const { ctx } = input;
	const timer = ctx.runtime.createTimerHandle();
	type IntentState =
		| { readonly kind: "idle" }
		| { readonly kind: "delayed" }
		| { readonly kind: "starting" }
		| { readonly kind: "holding"; readonly release: () => void };
	let state: IntentState = { kind: "idle" };
	const sources = new Set<"pointer" | "focus" | "touch">();
	let detachTouchScroll: (() => void) | undefined;

	function detachTouchCleanup(): void {
		detachTouchScroll?.();
		detachTouchScroll = undefined;
	}

	function startHold(pending: IntentState): void {
		if (state !== pending) {
			return;
		}
		const starting = { kind: "starting" } as const;
		state = starting;
		const href = input.getHref();
		if (state !== starting) {
			return;
		}
		if (href === undefined) {
			state = { kind: "idle" };
			return;
		}
		const url = Result.try(() => new URL(href, window.location.href));
		if (Result.isFailure(url) || !checkNavigableOrigin(url.success)) {
			state = { kind: "idle" };
			return;
		}
		const release = holdPrefetch(ctx, url.success);
		if (state !== starting) {
			release();
			return;
		}
		state = { kind: "holding", release };
	}

	function releaseHold(): void {
		detachTouchCleanup();
		const previous = state;
		state = { kind: "idle" };
		if (previous.kind === "delayed") {
			timer.cancel();
		} else if (previous.kind === "holding") {
			previous.release();
		}
	}

	function releaseSource(source: "pointer" | "focus" | "touch"): void {
		sources.delete(source);
		if (sources.size === 0) {
			releaseHold();
		}
	}

	function attachTouchLeakGuard(): void {
		if (detachTouchScroll !== undefined) {
			return;
		}
		function handleScrollOrCancel(): void {
			sources.delete("pointer");
			sources.delete("touch");
			if (sources.size === 0) {
				releaseHold();
			} else {
				detachTouchCleanup();
			}
		}
		window.addEventListener("scroll", handleScrollOrCancel, {
			passive: true,
			capture: true,
		});
		window.addEventListener("pointercancel", handleScrollOrCancel, {
			passive: true,
		});
		window.addEventListener("touchcancel", handleScrollOrCancel, {
			passive: true,
		});
		detachTouchScroll = () => {
			window.removeEventListener("scroll", handleScrollOrCancel, {
				capture: true,
			});
			window.removeEventListener("pointercancel", handleScrollOrCancel);
			window.removeEventListener("touchcancel", handleScrollOrCancel);
		};
	}

	return {
		start: (source, delayMillis) => {
			if (source !== "touch") {
				const validatedDelay = validatePrefetchDelayMillis(delayMillis);
				if (Result.isFailure(validatedDelay)) {
					reportFailure(ctx, "link", validatedDelay.failure);
					return;
				}
				sources.add(source);
				if (ctx.pointerModality === "touch") {
					attachTouchLeakGuard();
				}
				if (state.kind !== "idle") {
					return;
				}
				const pending: IntentState = { kind: "delayed" };
				state = pending;
				timer.schedule(validatedDelay.success, () => {
					startHold(pending);
				});
				return;
			}
			sources.add(source);
			attachTouchLeakGuard();
			if (state.kind !== "idle") {
				return;
			}
			const pending: IntentState = { kind: "idle" };
			state = pending;
			startHold(pending);
		},
		end: (source) => {
			if (source === "pointer" && ctx.pointerModality === "touch") {
				attachTouchLeakGuard();
				return;
			}
			releaseSource(source);
		},
		cancelPointer: () => {
			sources.delete("touch");
			releaseSource("pointer");
		},
		reset: () => {
			sources.clear();
			releaseHold();
		},
	};
}
