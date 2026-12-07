import * as Effect from "effect/Effect";
import * as Scope from "effect/Scope";
import { retainClientOutputs } from "./client-output-resources.ts";
import type { CommittedFrame, RouteEntry } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { getFreshnessDemand } from "./freshness.ts";
import type { PreparedPage } from "./prepare.ts";
import { MAX_TIMER_MILLIS } from "./runtime.ts";
import { getCoreState } from "./state.ts";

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
	const key = prepared.destination;
	if (initial.kind === "stale") {
		ctx.retainedOutputs.remove(key);
		return;
	}
	if (
		ctx.retainedOutputs.get(key)?.prepared.readSequence ===
		prepared.readSequence
	) {
		return;
	}
	ctx.retainedOutputs.put(
		key,
		Effect.gen(function* () {
			const release = retainClientOutputs(prepared.entries);
			yield* Effect.addFinalizer(() => Effect.sync(release));
			const timer = ctx.runtime.createTimerHandle(yield* Scope.Scope);
			function expire(): void {
				const next = readWindow();
				if (next.kind === "fresh") {
					timer.schedule(next.delayMillis, expire);
				} else {
					ctx.retainedOutputs.remove(key);
				}
			}
			timer.schedule(initial.delayMillis, expire);
			return { prepared, expiresAt };
		}),
	);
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
		ctx.retainedOutputs.remove(destination);
		return undefined;
	}
	return retained.prepared;
}

export type PageSelection = {
	readonly destinations: ReadonlySet<string>;
	readonly patterns: ReadonlySet<string>;
};

export function checkSelectedPage(
	selection: PageSelection,
	page: Pick<PreparedPage, "destination" | "records">,
): boolean {
	return (
		selection.destinations.has(page.destination) ||
		page.records.some((record) => selection.patterns.has(record.pattern))
	);
}

export function evictRetainedOutputs(
	ctx: ClientCtx,
	selection: PageSelection,
): void {
	for (const [destination, retained] of ctx.retainedOutputs.entries()) {
		if (checkSelectedPage(selection, retained.prepared)) {
			ctx.retainedOutputs.remove(destination);
		}
	}
}

/**
 * Resolves the page retention window for a matched route chain.
 *
 * Because retaining a page reuses every matched position's server and client
 * outputs without contacting the server, every position in `entries` must
 * explicitly declare `staleTimeMillis`. When all positions opt in, the page is
 * retained for the minimum declared duration across the chain.
 */
export function resolvePageStaleTimeMillis(
	entries: ReadonlyArray<RouteEntry>,
): number | undefined {
	if (entries.length === 0) {
		return undefined;
	}
	let minMillis: number | undefined;
	for (const entry of entries) {
		const millis = entry.view?.staleTimeMillis;
		if (millis === undefined) {
			return undefined;
		}
		minMillis =
			minMillis === undefined ? millis : Math.min(minMillis, millis);
	}
	return minMillis;
}

/**
 * Retains `frame` (or its backing `prepared` page) when the frame is still the
 * active committed frame on the current generation, has no error, and every
 * position in its matched route chain declares `staleTimeMillis`.
 */
export function retainCommittedFrameOutputs(
	ctx: ClientCtx,
	input: {
		readonly frame: CommittedFrame;
		readonly prepared?: PreparedPage | undefined;
		readonly generation: number;
	},
): void {
	const pageStaleMillis = resolvePageStaleTimeMillis(input.frame.entries);
	const current = getCoreState(ctx);
	if (
		input.frame.error === undefined &&
		pageStaleMillis !== undefined &&
		current.lifecycle === "ready" &&
		current.frame === input.frame &&
		input.generation === ctx.generation
	) {
		retainOutputs(ctx, {
			prepared: input.prepared ?? input.frame,
			ttlMillis: pageStaleMillis,
		});
	}
}

export function retireOutputs(ctx: ClientCtx): void {
	ctx.retainedOutputs.clear();
}
