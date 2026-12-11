import * as Result from "effect/Result";
import { coreStateAtom } from "./atoms.ts";
import type { CoreSlices, CoreState } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { reportFailure } from "./events.ts";
import type { BuildSkew } from "./types.ts";

/** Reads the client's current internal state safely, even after registry disposal. */
export function getCoreState(ctx: ClientCtx): CoreState {
	return ctx.coreState;
}

/** Writes the client's internal state into its `AtomRegistry`, isolating subscriber errors. */
export function writeCoreState(ctx: ClientCtx, next: CoreState): void {
	if (ctx.coreState === next || ctx.coreState.lifecycle === "disposed") {
		return;
	}
	ctx.coreState = next;
	const notified = Result.try(() => {
		ctx.registry.set(coreStateAtom, next);
	});
	if (Result.isFailure(notified)) {
		reportFailure(ctx, "listener", notified.failure);
	}
}

/** Changes selected fields of the internal state and publishes derived atoms. */
export function patchState(ctx: ClientCtx, patch: Partial<CoreSlices>): void {
	updateState(ctx, (state) => {
		return { ...state, ...patch };
	});
}

/** Replaces the internal state and publishes derived atoms unless the client is disposed. */
export function updateState(
	ctx: ClientCtx,
	updateFn: (state: CoreState) => CoreState,
): void {
	const current = getCoreState(ctx);
	if (current.lifecycle === "disposed") {
		return;
	}
	writeCoreState(ctx, updateFn(current));
}

/**
 * Records build skew in the state. The loaded build ID never changes. A skew
 * with the same request kind, requested href, and server build ID as the last
 * recorded skew is not recorded again; a skew that equals an earlier one but
 * not the last one is recorded again.
 */
export function reportBuildSkew(ctx: ClientCtx, skew: BuildSkew): void {
	ctx.immediatePacks.clear();
	const key = `${skew.requestKind} ${skew.requestedHref} ${skew.serverBuildId ?? ""}`;
	if (ctx.lastSkewKey === key) {
		return;
	}
	ctx.lastSkewKey = key;
	patchState(ctx, { buildSkew: skew });
}
