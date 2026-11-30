import { retainClientOutputs } from "./client-output-resources.js";
import type { ClientCtx, RetainedOutputs } from "./ctx.js";
import { getFreshnessDemand } from "./freshness.js";
import type { PreparedPage } from "./prepare.js";

const MAX_TIMER_MILLIS = 2_147_483_647;

/*
Page outputs that a view's `staleTimeMillis` retains by destination. A visit
inside the window commits them without a request or a client loader run, and
keeps the time of the read. A demand, an invalidation, a build refusal, and a
development update retire them early.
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
			now: Date.now(),
			readGeneration: prepared.generation,
			generation: ctx.generation,
		});
	}
	const initial = readWindow();
	if (initial.kind === "stale") {
		if (previous !== undefined) {
			ctx.retainedOutputs.delete(prepared.destination);
			releaseRetainedOutputs(previous);
		}
		return;
	}
	if (previous?.prepared.readSequence === prepared.readSequence) {
		return;
	}
	const releaseOutputs = retainClientOutputs(prepared.entries);
	const retained: RetainedOutputs = {
		prepared,
		expiresAt,
		state: {
			kind: "retained",
			timer: setTimeout(expireRetainedOutputs, initial.delayMillis),
			releaseOutputs,
		},
	};
	ctx.retainedOutputs.set(prepared.destination, retained);
	if (previous !== undefined) {
		releaseRetainedOutputs(previous);
	}

	function expireRetainedOutputs(): void {
		if (
			retained.state.kind === "released" ||
			ctx.retainedOutputs.get(prepared.destination) !== retained
		) {
			return;
		}
		const next = readWindow();
		if (next.kind === "fresh") {
			retained.state = {
				...retained.state,
				timer: setTimeout(expireRetainedOutputs, next.delayMillis),
			};
			return;
		}
		ctx.retainedOutputs.delete(prepared.destination);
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
			now: Date.now(),
			generation: ctx.generation,
			readGeneration: retained.prepared.generation,
		}).kind === "stale"
	) {
		ctx.retainedOutputs.delete(destination);
		releaseRetainedOutputs(retained);
		return undefined;
	}
	return retained.prepared;
}

export function retireOutputs(ctx: ClientCtx): void {
	const retired = [...ctx.retainedOutputs.values()];
	ctx.retainedOutputs.clear();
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
	clearTimeout(state.timer);
	state.releaseOutputs();
}
