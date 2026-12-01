import { retainClientOutputs } from "./client-output-resources.js";
import type { ClientCtx, RetainedOutputs } from "./ctx.js";
import { getFreshnessDemand } from "./freshness.js";
import type { PreparedPage } from "./prepare.js";

const MAX_TIMER_MILLIS = 2_147_483_647;
const MAX_RETAINED_OUTPUTS = 64;

/*
Page outputs that a view's `staleTimeMillis` retains by destination, bounded by
an LRU cap (`MAX_RETAINED_OUTPUTS`). A visit inside the window commits them
without a server request (re-running client loaders only when `historyState`
changed), and keeps the time of the read. Expiry timers run in Effect's
`FiberMap` (`ctx.runtime`) and cancel cleanly on eviction or disposal.
*/

/** The next expiry check fits the browser timer range even for a longer retention window. */
export function readRetentionWindow(input: {
	readonly expiresAt: number;
	readonly now: number;
	readonly generation: number;
	readonly readGeneration: number;
}):
	| { readonly kind: "stale" }
	| { readonly kind: "fresh"; readonly delayMillis: number } {
	const remaining = input.expiresAt - input.now;
	return input.readGeneration !== input.generation || remaining <= 0
		? { kind: "stale" }
		: { kind: "fresh", delayMillis: Math.min(remaining, MAX_TIMER_MILLIS) };
}

export function retainOutputs(
	ctx: ClientCtx,
	input: { readonly prepared: PreparedPage; readonly ttlMillis: number },
): void {
	const { prepared } = input;
	const demand = getFreshnessDemand(ctx.freshness);
	if (demand !== null && prepared.readSequence <= demand.afterSequence) {
		return;
	}
	const previous = ctx.retainedOutputs.get(prepared.destination);
	const expiresAt = prepared.preparedAt + input.ttlMillis;
	function readWindow() {
		return readRetentionWindow({
			expiresAt,
			now: ctx.runtime.currentTimeMillis(),
			readGeneration: prepared.generation,
			generation: ctx.generation,
		});
	}
	const initial = readWindow();
	if (initial.kind === "stale") {
		if (previous !== undefined) {
			ctx.retainedOutputs.delete(prepared.destination);
			ctx.runtime.cancelRetentionExpiry(prepared.destination);
			releaseRetainedOutputs(previous);
		}
		return;
	}
	if (previous?.prepared.readSequence === prepared.readSequence) {
		// Touch for LRU recency.
		ctx.retainedOutputs.delete(prepared.destination);
		ctx.retainedOutputs.set(prepared.destination, previous);
		return;
	}
	const releaseOutputs = retainClientOutputs(prepared.entries);
	const retained: RetainedOutputs = {
		prepared,
		expiresAt,
		state: {
			kind: "retained",
			releaseOutputs,
		},
	};
	ctx.retainedOutputs.delete(prepared.destination);
	ctx.retainedOutputs.set(prepared.destination, retained);
	if (previous !== undefined) {
		releaseRetainedOutputs(previous);
	}
	evictLeastRecentlyUsed(ctx);

	function scheduleNext(delayMillis: number): void {
		ctx.runtime.scheduleRetentionExpiry({
			key: prepared.destination,
			delayMillis,
			onExpire: () => {
				if (
					retained.state.kind === "released" ||
					ctx.retainedOutputs.get(prepared.destination) !== retained
				) {
					return;
				}
				const next = readWindow();
				if (next.kind === "fresh") {
					scheduleNext(next.delayMillis);
					return;
				}
				ctx.retainedOutputs.delete(prepared.destination);
				releaseRetainedOutputs(retained);
			},
		});
	}

	scheduleNext(initial.delayMillis);
}

function evictLeastRecentlyUsed(ctx: ClientCtx): void {
	while (ctx.retainedOutputs.size > MAX_RETAINED_OUTPUTS) {
		const oldest = ctx.retainedOutputs.entries().next();
		if (oldest.done) {
			break;
		}
		const [destination, retained] = oldest.value;
		ctx.retainedOutputs.delete(destination);
		ctx.runtime.cancelRetentionExpiry(destination);
		releaseRetainedOutputs(retained);
	}
}

/** The retained page for a destination while its window is open. */
export function findRetainedOutputs(
	ctx: ClientCtx,
	destination: string,
): PreparedPage | undefined {
	const retained = ctx.retainedOutputs.get(destination);
	if (retained === undefined) {
		return undefined;
	}
	if (
		readRetentionWindow({
			expiresAt: retained.expiresAt,
			now: ctx.runtime.currentTimeMillis(),
			generation: ctx.generation,
			readGeneration: retained.prepared.generation,
		}).kind === "stale"
	) {
		ctx.retainedOutputs.delete(destination);
		ctx.runtime.cancelRetentionExpiry(destination);
		releaseRetainedOutputs(retained);
		return undefined;
	}
	// Refresh LRU position.
	ctx.retainedOutputs.delete(destination);
	ctx.retainedOutputs.set(destination, retained);
	return retained.prepared;
}

/** Evicts retained pages matching scoped destinations or route patterns. */
export function evictRetainedOutputs(
	ctx: ClientCtx,
	scope: {
		readonly destinations?: ReadonlyArray<string>;
		readonly patterns?: ReadonlyArray<string>;
	},
): void {
	const destinationSet =
		scope.destinations === undefined
			? undefined
			: new Set(scope.destinations);
	const patternSet =
		scope.patterns === undefined ? undefined : new Set(scope.patterns);
	for (const [destination, retained] of Array.from(
		ctx.retainedOutputs.entries(),
	)) {
		const matchesDestination =
			destinationSet !== undefined && destinationSet.has(destination);
		const matchesPattern =
			patternSet !== undefined &&
			retained.prepared.entries.some((entry) =>
				patternSet.has(entry.pattern),
			);
		if (matchesDestination || matchesPattern) {
			ctx.retainedOutputs.delete(destination);
			ctx.runtime.cancelRetentionExpiry(destination);
			releaseRetainedOutputs(retained);
		}
	}
}

export function retireOutputs(ctx: ClientCtx): void {
	const retired = [...ctx.retainedOutputs.values()];
	ctx.retainedOutputs.clear();
	ctx.runtime.clearRetentionExpiries();
	for (const retained of retired) {
		releaseRetainedOutputs(retained);
	}
}

function releaseRetainedOutputs(retained: RetainedOutputs): void {
	const state = retained.state;
	if (state.kind === "released") {
		return;
	}
	retained.state = { kind: "released" };
	state.releaseOutputs();
}
