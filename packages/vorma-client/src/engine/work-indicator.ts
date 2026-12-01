import {
	callWithResult,
	createErrorResult,
	createSuccessResult,
	type Result,
} from "primitives-ts/results";
import type { CoreState } from "./core-state.js";
import type { ClientCtx } from "./ctx.js";
import { reportFailure } from "./events.js";
import { MAX_TIMER_MILLIS } from "./runtime.js";
import { patchState } from "./state.js";

/*
Per-client work indicator built on an explicit four-state lifecycle machine and
one Effect `FiberHandle` timer (`ctx.runtime`). Application promises tracked via
`includeInWorkIndicatorOnCtx` live on `ctx.applicationActivity` with zero
module-level mutable state.
*/

export type WorkIndicatorConfigError = {
	readonly kind: "invalid-delay";
	readonly delay: "show" | "hide";
	readonly delayMillis: number;
};

function notifyApplicationActivity(ctx: ClientCtx): void {
	for (const listener of Array.from(ctx.applicationActivity.listeners)) {
		const called = callWithResult(listener);
		if (called.kind === "error") {
			reportFailure(ctx, "listener", called.error);
		}
	}
}

/** Includes the promise's work in `ctx`'s work indicator until settlement and returns the same promise. */
export function includeInWorkIndicatorOnCtx<Value>(
	ctx: ClientCtx,
	promise: Promise<Value>,
): Promise<Value> {
	ctx.applicationActivity.activeCount += 1;
	notifyApplicationActivity(ctx);
	let settled = false;
	function markSettled(): void {
		if (settled) {
			return;
		}
		settled = true;
		ctx.applicationActivity.activeCount = Math.max(
			0,
			ctx.applicationActivity.activeCount - 1,
		);
		notifyApplicationActivity(ctx);
	}
	void promise.then(markSettled, markSettled);
	return promise;
}

/**
 * Whether any tracked work on `ctx` counts toward the indicator: application
 * promises, navigations, revalidations, and endpoint calls that do not skip it.
 * Prefetches never count.
 */
function checkIncludedWork(ctx: ClientCtx, state: CoreState): boolean {
	const options = ctx.options.workIndicator;
	if (options === undefined) {
		return false;
	}
	return (
		ctx.applicationActivity.activeCount > 0 ||
		(options.skipNavs !== true &&
			state.nav !== undefined &&
			!state.nav.skipWorkIndicator) ||
		(options.skipRevalidations !== true &&
			(state.revalidation.phase === "scheduled" ||
				state.revalidation.phase === "running") &&
			!state.revalidation.skipWorkIndicator) ||
		(options.skipApiEndpointCalls !== true &&
			state.apiEndpointCalls.some((call) => !call.skipWorkIndicator))
	);
}

/** Starts the indicator for a client and returns its cleanup operation. */
export function startWorkIndicator(
	ctx: ClientCtx,
): Result<() => void, WorkIndicatorConfigError> {
	const options = ctx.options.workIndicator;
	if (options === undefined) {
		return createSuccessResult(() => undefined);
	}
	const { startDelayMillis, stopDelayMillis } = options;
	for (const delay of ["show", "hide"] as const) {
		const delayMillis =
			delay === "show" ? startDelayMillis : stopDelayMillis;
		if (
			!Number.isFinite(delayMillis) ||
			delayMillis < 0 ||
			delayMillis > MAX_TIMER_MILLIS
		) {
			return createErrorResult({
				kind: "invalid-delay",
				delay,
				delayMillis,
			});
		}
	}

	type VisibilityState =
		| { readonly kind: "hidden" }
		| { readonly kind: "showing-delayed"; readonly token: number }
		| { readonly kind: "visible" }
		| { readonly kind: "hiding-delayed"; readonly token: number }
		| { readonly kind: "disposed" };

	const timer = ctx.runtime.createTimerHandle();
	let visibility: VisibilityState = { kind: "hidden" };
	let nextToken = 0;

	function publishVisibility(visible: boolean): void {
		if (ctx.state.getValue().workIndicatorVisible !== visible) {
			patchState(ctx, { workIndicatorVisible: visible });
		}
	}

	function scheduleTransition(target: "visible" | "hidden"): void {
		nextToken += 1;
		const token = nextToken;
		visibility =
			target === "visible"
				? { kind: "showing-delayed", token }
				: { kind: "hiding-delayed", token };
		const delayMillis =
			target === "visible" ? startDelayMillis : stopDelayMillis;
		timer.schedule(delayMillis, () => {
			if (
				visibility.kind === "disposed" ||
				(visibility.kind !== "showing-delayed" &&
					visibility.kind !== "hiding-delayed") ||
				visibility.token !== token
			) {
				return;
			}
			const active = checkIncludedWork(ctx, ctx.state.getValue());
			visibility = active ? { kind: "visible" } : { kind: "hidden" };
			publishVisibility(active);
		});
	}

	function reconcile(): void {
		if (visibility.kind === "disposed") {
			return;
		}
		const active = checkIncludedWork(ctx, ctx.state.getValue());
		switch (visibility.kind) {
			case "hidden":
				if (active) {
					scheduleTransition("visible");
				}
				break;
			case "showing-delayed":
				if (!active) {
					timer.cancel();
					visibility = { kind: "hidden" };
				}
				break;
			case "visible":
				if (!active) {
					scheduleTransition("hidden");
				}
				break;
			case "hiding-delayed":
				if (active) {
					timer.cancel();
					visibility = { kind: "visible" };
				}
				break;
		}
	}

	const unsubscribeState = ctx.state.subscribe(reconcile);
	ctx.applicationActivity.listeners.add(reconcile);
	reconcile();

	return createSuccessResult(() => {
		if (visibility.kind === "disposed") {
			return;
		}
		visibility = { kind: "disposed" };
		timer.cancel();
		unsubscribeState();
		ctx.applicationActivity.listeners.delete(reconcile);
	});
}
