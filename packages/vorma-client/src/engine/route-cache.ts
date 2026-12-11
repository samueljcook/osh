import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import {
	checkOnlyClientOnlySearchChanged,
	checkPlainObject,
} from "../protocol/search.ts";
import type { RouteRecord } from "../protocol/wire.ts";
import { getActiveCandidate } from "./candidate-slot.ts";
import type { ClientCache } from "./client-cache.ts";
import { createClientCache } from "./client-cache.ts";
import type { CommittedFrame, RouteEntry } from "./core-state.ts";
import type { ClientCtx } from "./ctx.ts";
import { PrefetchError } from "./errors.ts";
import { getFreshnessDemand } from "./freshness.ts";
import type { LayerResources } from "./layer-resources.ts";
import { retainLayerResources } from "./layer-resources.ts";
import type { Preparation, PreparedPage } from "./prepare.ts";
import { startPreparation } from "./prepare.ts";
import type { ClientTimerHandle } from "./runtime.ts";
import {
	addSyncFinalizer,
	checkScopeClosed,
	closeScope,
	MAX_TIMER_MILLIS,
} from "./runtime.ts";
import { getCoreState, patchState, reportBuildSkew } from "./state.ts";
import { readDestination } from "./targets.ts";
import type { BuildSkew, LayerDataState, PrefetchResult } from "./types.ts";

/*
Unified route cache and speculative preparation store.
Combines destination-level in-flight prefetch coordination, destination-level
fresh retention (blocking fast-paths), and per-layer freshness and SWR retention
(`staleTimeMillis` + `retainTimeMillis`) under one explicit state machine
(`inflight | fresh | stale | ended`) with prompt Effect `Scope` teardown on TTL
expiry.
*/

const MAX_RETAINED_DESTINATIONS = 64;
const MAX_RETAINED_LAYERS = 256;

export type PrefetchExit = Exit.Exit<PrefetchResult, PrefetchError>;
export type PrefetchObserver = {
	readonly resolve: (exit: PrefetchExit) => void;
};
export type PrefetchEnd = PrefetchExit;

type InflightOwners = {
	readonly scope: Scope.Closeable;
	readonly handles: Set<object>;
	readonly observers: Set<PrefetchObserver>;
};

/** Explicit state machine for an in-flight destination preparation. */
export type InflightPrefetchState =
	| (InflightOwners & {
			readonly kind: "inflight";
			readonly phase: "starting";
	  })
	| (InflightOwners & {
			readonly kind: "inflight";
			readonly phase: "preparing";
			readonly preparation: Preparation;
	  })
	| (InflightOwners & {
			readonly kind: "inflight";
			readonly phase: "ready";
			readonly preparation: Preparation;
			readonly keepers: Set<object>;
	  })
	| { readonly kind: "ended"; readonly exit: PrefetchEnd };

type InflightEvent =
	| { readonly kind: "start"; readonly preparation: Preparation }
	| { readonly kind: "ready" };

/** Advances an in-flight prefetch through `starting -> preparing -> ready`. */
export function transitionInflightPrefetch(
	state: InflightPrefetchState,
	event: InflightEvent,
): InflightPrefetchState {
	if (state.kind !== "inflight") {
		return state;
	}
	switch (event.kind) {
		case "start":
			return state.phase === "starting"
				? {
						...state,
						phase: "preparing",
						preparation: event.preparation,
					}
				: state;
		case "ready":
			return state.phase === "preparing"
				? { ...state, phase: "ready", keepers: new Set() }
				: state;
	}
}

/** Terminates an in-flight prefetch into `ended`, normalizing pre-start adoption to `superseded`. */
export function endInflightPrefetch(
	state: InflightPrefetchState,
	exit: PrefetchEnd,
): Extract<InflightPrefetchState, { readonly kind: "ended" }> {
	if (state.kind === "ended") {
		return state;
	}
	const normalized =
		state.phase === "starting" &&
		Exit.isSuccess(exit) &&
		exit.value.kind === "taken-by-nav"
			? Exit.succeed<PrefetchResult>({ kind: "superseded" })
			: exit;
	return { kind: "ended", exit: normalized };
}

/** A ready caller can keep one unheld destination until another preparation replaces it. */
export function decideInflightRelease(
	state: InflightPrefetchState,
): "unchanged" | "keep" | "retire" {
	if (state.kind === "ended" || state.handles.size > 0) {
		return "unchanged";
	}
	return state.phase === "ready" && state.keepers.size > 0
		? "keep"
		: "retire";
}

/** Explicit state machine for a retained destination snapshot. */
export type RetainedDestinationState =
	| {
			readonly kind: "fresh";
			readonly prepared: PreparedPage;
			readonly freshUntil: number;
			readonly retainUntil: number;
			readonly release: () => void;
			readonly timer: ClientTimerHandle;
	  }
	| {
			readonly kind: "stale";
			readonly prepared: PreparedPage;
			readonly retainUntil: number;
			readonly release: () => void;
			readonly timer: ClientTimerHandle;
	  }
	| { readonly kind: "ended" };

/** Cached per-layer data snapshot retained independently of ancestor cache opt-in. */
export type CachedLayerData = {
	readonly key: string;
	readonly pattern: string;
	readonly destination: string;
	readonly hasServerLoader: boolean;
	readonly rawServerOutput: unknown;
	readonly hasClientLoader: boolean;
	readonly rawClientOutput: unknown;
	readonly historyState: unknown;
	readonly layerResources: LayerResources;
	readonly preparedAt: number;
	readonly readSequence: number;
	readonly generation: number;
};

/** Explicit state machine for a per-layer cache entry. */
export type CachedLayerState =
	| {
			readonly kind: "fresh";
			readonly data: CachedLayerData;
			readonly freshUntil: number;
			readonly retainUntil: number;
			readonly release: () => void;
			readonly timer: ClientTimerHandle;
	  }
	| {
			readonly kind: "stale";
			readonly data: CachedLayerData;
			readonly retainUntil: number;
			readonly release: () => void;
			readonly timer: ClientTimerHandle;
	  }
	| { readonly kind: "ended" };

/** Result of looking up a cached layer entry by `(pattern, params, splat, search)`. */
export type LayerCacheLookup =
	| {
			readonly kind: "fresh";
			readonly data: CachedLayerData;
	  }
	| {
			readonly kind: "stale";
			readonly data: CachedLayerData;
	  };

export type InflightDestinationEntry = {
	readonly destination: string;
	readonly href: string;
	state: InflightPrefetchState;
	routes:
		| { readonly kind: "pending"; readonly excluded: Set<string> }
		| {
				readonly kind: "received";
				readonly records: ReadonlyArray<RouteRecord>;
		  };
};

/** Unified route cache store owned by `ClientCtx`. */
export type RouteCacheStore = {
	readonly inflight: Map<string, InflightDestinationEntry>;
	readonly destinations: ClientCache<RetainedDestinationState>;
	readonly layers: ClientCache<CachedLayerState>;
};

export type PageSelection = {
	readonly destinations: ReadonlySet<string>;
	readonly patterns: ReadonlySet<string>;
};

/** Creates a fresh `RouteCacheStore` whose timers and retained scopes close when `owner` closes. */
export function createRouteCacheStore(owner: Scope.Closeable): RouteCacheStore {
	return {
		inflight: new Map(),
		destinations: createClientCache<RetainedDestinationState>({
			owner,
			capacity: MAX_RETAINED_DESTINATIONS,
			onEvictFn: (entry) => {
				if (entry.kind === "ended") {
					return;
				}
				entry.timer.cancel();
				entry.release();
			},
		}),
		layers: createClientCache<CachedLayerState>({
			owner,
			capacity: MAX_RETAINED_LAYERS,
			onEvictFn: (entry) => {
				if (entry.kind === "ended") {
					return;
				}
				entry.timer.cancel();
				entry.release();
			},
		}),
	};
}

/** Evaluates a retention deadline against the current monotonic clock and generation. */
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

/** Evaluates dual fresh/retain windows for unified `fresh | stale | ended` transitions. */
export function evaluateDualRetentionWindow(input: {
	readonly freshUntil: number;
	readonly retainUntil: number;
	readonly now: number;
	readonly generation: number;
	readonly readGeneration: number;
}):
	| { readonly kind: "fresh"; readonly delayMillis: number }
	| { readonly kind: "stale"; readonly delayMillis: number }
	| { readonly kind: "ended" } {
	if (input.readGeneration !== input.generation) {
		return { kind: "ended" };
	}
	const freshRemaining = input.freshUntil - input.now;
	if (freshRemaining > 0) {
		return {
			kind: "fresh",
			delayMillis: Math.min(freshRemaining, MAX_TIMER_MILLIS),
		};
	}
	const retainRemaining = input.retainUntil - input.now;
	if (retainRemaining > 0) {
		return {
			kind: "stale",
			delayMillis: Math.min(retainRemaining, MAX_TIMER_MILLIS),
		};
	}
	return { kind: "ended" };
}

function canonicalizeKeyValue(
	value: unknown,
	seen: WeakSet<object>,
): Result.Result<unknown, undefined> {
	if (
		value === null ||
		typeof value === "string" ||
		typeof value === "number" ||
		typeof value === "boolean" ||
		value === undefined
	) {
		return Result.succeed(value);
	}
	if (typeof value !== "object" || seen.has(value)) {
		return Result.fail(undefined);
	}
	seen.add(value);
	if (Array.isArray(value)) {
		const items: Array<unknown> = [];
		for (const item of value) {
			const normalized = canonicalizeKeyValue(item, seen);
			if (Result.isFailure(normalized)) {
				seen.delete(value);
				return normalized;
			}
			items.push(normalized.success);
		}
		seen.delete(value);
		return Result.succeed(items);
	}
	if (!checkPlainObject(value)) {
		seen.delete(value);
		return Result.fail(undefined);
	}
	const sorted = Object.create(null) as Record<string, unknown>;
	for (const key of Object.keys(value).sort()) {
		const entry = (value as Record<string, unknown>)[key];
		if (entry !== undefined) {
			const normalized = canonicalizeKeyValue(entry, seen);
			if (Result.isFailure(normalized)) {
				seen.delete(value);
				return normalized;
			}
			Object.defineProperty(sorted, key, {
				value: normalized.success,
				enumerable: true,
				writable: true,
				configurable: true,
			});
		}
	}
	seen.delete(value);
	return Result.succeed(sorted);
}

/** Builds a canonical per-layer cache key for `(pattern, params, splatValues, input)`. */
export function buildLayerCacheKey(input: {
	readonly pattern: string;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
	readonly searchInput: unknown;
}): string | undefined {
	const normalizedParams = canonicalizeKeyValue(input.params, new WeakSet());
	if (Result.isFailure(normalizedParams)) {
		return undefined;
	}
	const normalizedSearch = canonicalizeKeyValue(
		input.searchInput,
		new WeakSet(),
	);
	if (Result.isFailure(normalizedSearch)) {
		return undefined;
	}
	const encoded = Result.try(() => {
		return JSON.stringify([
			input.pattern,
			normalizedParams.success,
			input.splatValues,
			normalizedSearch.success,
		]);
	});
	return Result.isSuccess(encoded) ? encoded.success : undefined;
}

/** Extracts raw data from a `LayerDataState` when ready, or passes raw blocking data through. */
function unwrapLayerOutput(input: {
	readonly value: unknown;
	readonly isImmediate: boolean;
	readonly present: boolean;
}): { readonly ready: boolean; readonly raw: unknown } {
	if (!input.present) {
		return { ready: true, raw: undefined };
	}
	if (!input.isImmediate) {
		return { ready: true, raw: input.value };
	}
	const state = input.value as LayerDataState<unknown> | undefined;
	if (state !== undefined && state.kind === "ready" && !state.revalidating) {
		return { ready: true, raw: state.data };
	}
	return { ready: false, raw: undefined };
}

/**
 * Resolves the destination-level fresh retention window for a matched route
 * chain. Because skipping the server request reuses every matched position's
 * outputs, every position in `entries` must declare `staleTimeMillis` (using
 * the minimum duration across the chain).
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

/** Retains one individual route layer according to its `staleTimeMillis` and `retainTimeMillis`. */
export function retainLayerEntry(
	ctx: ClientCtx,
	input: {
		readonly entry: RouteEntry;
		readonly record: RouteRecord | undefined;
		readonly destination: string;
		readonly historyState: unknown;
		readonly preparedAt: number;
		readonly readSequence: number;
		readonly generation: number;
	},
): void {
	const { entry, record } = input;
	const staleTimeMillis = entry.view?.staleTimeMillis ?? 0;
	const retainTimeMillis = entry.view?.retainTimeMillis ?? 0;
	const effectiveRetainMillis = Math.max(staleTimeMillis, retainTimeMillis);
	if (effectiveRetainMillis <= 0) {
		return;
	}
	const demand = getFreshnessDemand(ctx.freshness);
	if (demand !== null && input.readSequence <= demand.afterSequence) {
		return;
	}
	const isImmediate = record?.transitionMode === "immediate";
	const hasServerLoader = record?.hasServerLoader ?? false;
	const hasClientLoader = entry.view?.clientLoader !== undefined;

	const serverUnwrapped = unwrapLayerOutput({
		value: entry.match.serverOutput,
		isImmediate,
		present: hasServerLoader,
	});
	const clientUnwrapped = unwrapLayerOutput({
		value: entry.match.clientOutput,
		isImmediate,
		present: hasClientLoader,
	});
	if (!serverUnwrapped.ready || !clientUnwrapped.ready) {
		return;
	}
	const key = buildLayerCacheKey({
		pattern: entry.match.pattern,
		params: entry.match.params,
		splatValues: entry.match.splatValues,
		searchInput: entry.match.input,
	});
	if (key === undefined) {
		return;
	}
	const existing = ctx.routeCache.layers.get(key);
	if (
		existing !== undefined &&
		existing.kind !== "ended" &&
		existing.data.readSequence === input.readSequence
	) {
		return;
	}
	const freshUntil = input.preparedAt + staleTimeMillis;
	const retainUntil = input.preparedAt + effectiveRetainMillis;
	const initial = evaluateDualRetentionWindow({
		freshUntil,
		retainUntil,
		now: ctx.runtime.monotonicTimeMillis(),
		generation: ctx.generation,
		readGeneration: input.generation,
	});
	if (initial.kind === "ended") {
		ctx.routeCache.layers.remove(key);
		return;
	}
	const release = entry.layerResources.retain();
	if (release === undefined) {
		return;
	}
	const timer = ctx.runtime.createTimerHandle();
	const data: CachedLayerData = {
		key,
		pattern: entry.match.pattern,
		destination: input.destination,
		hasServerLoader,
		rawServerOutput: serverUnwrapped.raw,
		hasClientLoader,
		rawClientOutput: clientUnwrapped.raw,
		historyState: input.historyState,
		layerResources: entry.layerResources,
		preparedAt: input.preparedAt,
		readSequence: input.readSequence,
		generation: input.generation,
	};

	function stepExpiry(): void {
		const next = evaluateDualRetentionWindow({
			freshUntil,
			retainUntil,
			now: ctx.runtime.monotonicTimeMillis(),
			generation: ctx.generation,
			readGeneration: input.generation,
		});
		if (next.kind === "ended") {
			ctx.routeCache.layers.remove(key!);
			return;
		}
		if (next.kind === "fresh") {
			timer.schedule(next.delayMillis, stepExpiry);
			return;
		}
		// Transition fresh -> stale while keeping the layer's Effect Scope alive until retainUntil.
		const current = ctx.routeCache.layers.get(key!);
		if (current !== undefined && current.kind === "fresh") {
			const staleState: CachedLayerState = {
				kind: "stale",
				data: current.data,
				retainUntil: current.retainUntil,
				release: current.release,
				timer: current.timer,
			};
			// Update in place without triggering onEvictFn.
			ctx.routeCache.layers.replaceInPlace(key!, staleState);
		}
		timer.schedule(next.delayMillis, stepExpiry);
	}

	const initialState: CachedLayerState =
		initial.kind === "fresh"
			? {
					kind: "fresh",
					data,
					freshUntil,
					retainUntil,
					release,
					timer,
				}
			: {
					kind: "stale",
					data,
					retainUntil,
					release,
					timer,
				};
	timer.schedule(initial.delayMillis, stepExpiry);
	ctx.routeCache.layers.put(key, initialState);
}

/** Looks up a per-layer cache entry, advancing expiry state synchronously if a deadline has passed. */
export function findCachedLayer(
	ctx: ClientCtx,
	input: {
		readonly pattern: string;
		readonly params: Readonly<Record<string, string>>;
		readonly splatValues: ReadonlyArray<string>;
		readonly searchInput: unknown;
	},
): LayerCacheLookup | undefined {
	const key = buildLayerCacheKey(input);
	if (key === undefined) {
		return undefined;
	}
	const entry = ctx.routeCache.layers.get(key);
	if (entry === undefined || entry.kind === "ended") {
		return undefined;
	}
	const freshUntil = entry.kind === "fresh" ? entry.freshUntil : 0;
	const retentionWindow = evaluateDualRetentionWindow({
		freshUntil,
		retainUntil: entry.retainUntil,
		now: ctx.runtime.monotonicTimeMillis(),
		generation: ctx.generation,
		readGeneration: entry.data.generation,
	});
	if (retentionWindow.kind === "ended") {
		ctx.routeCache.layers.remove(key);
		return undefined;
	}
	if (retentionWindow.kind === "stale" && entry.kind === "fresh") {
		ctx.routeCache.layers.replaceInPlace(key, {
			kind: "stale",
			data: entry.data,
			retainUntil: entry.retainUntil,
			release: entry.release,
			timer: entry.timer,
		});
		return { kind: "stale", data: entry.data };
	}
	return { kind: retentionWindow.kind, data: entry.data };
}

/** Retains a prepared destination and every eligible individual layer in the unified route cache. */
export function retainPreparedOutputs(
	ctx: ClientCtx,
	input: { readonly prepared: PreparedPage },
): void {
	const { prepared } = input;
	if (
		prepared.error !== undefined ||
		getCoreState(ctx).lifecycle !== "ready" ||
		prepared.generation !== ctx.generation
	) {
		return;
	}
	const demand = getFreshnessDemand(ctx.freshness);
	if (demand !== null && prepared.readSequence <= demand.afterSequence) {
		return;
	}

	// Retain each individual layer independently (without requiring ancestors to declare staleTimeMillis),
	// preserving the original TTL for any position reused from a fresh cache entry.
	for (let index = 0; index < prepared.entries.length; index += 1) {
		if (prepared.reusedLayerIndices?.has(index) === true) {
			continue;
		}
		retainLayerEntry(ctx, {
			entry: prepared.entries[index]!,
			record: prepared.records[index],
			destination: prepared.destination,
			historyState: prepared.historyState,
			preparedAt: prepared.preparedAt,
			readSequence: prepared.readSequence,
			generation: prepared.generation,
		});
	}

	const pageStaleMillis = resolvePageStaleTimeMillis(prepared.entries);
	if (pageStaleMillis === undefined) {
		return;
	}
	const freshUntil = prepared.preparedAt + pageStaleMillis;
	const retainUntil = freshUntil;
	const key = prepared.destination;
	const initial = evaluateDualRetentionWindow({
		freshUntil,
		retainUntil,
		now: ctx.runtime.monotonicTimeMillis(),
		generation: ctx.generation,
		readGeneration: prepared.generation,
	});
	if (initial.kind === "ended") {
		ctx.routeCache.destinations.remove(key);
		return;
	}
	const existing = ctx.routeCache.destinations.get(key);
	if (
		existing !== undefined &&
		existing.kind !== "ended" &&
		existing.prepared.readSequence === prepared.readSequence
	) {
		return;
	}
	const release = retainLayerResources(prepared.entries);
	const timer = ctx.runtime.createTimerHandle();
	function expire(): void {
		const next = evaluateDualRetentionWindow({
			freshUntil,
			retainUntil,
			now: ctx.runtime.monotonicTimeMillis(),
			generation: ctx.generation,
			readGeneration: prepared.generation,
		});
		if (next.kind === "fresh") {
			timer.schedule(next.delayMillis, expire);
		} else {
			ctx.routeCache.destinations.remove(key);
		}
	}
	timer.schedule(initial.delayMillis, expire);
	ctx.routeCache.destinations.put(key, {
		kind: "fresh",
		prepared,
		freshUntil,
		retainUntil,
		release,
		timer,
	});
}

/** Retains a committed frame (both destination fast-path and per-layer entries). */
export function retainCommittedFrameOutputs(
	ctx: ClientCtx,
	input: {
		readonly frame: CommittedFrame;
		readonly prepared?: PreparedPage | undefined;
		readonly generation: number;
	},
): void {
	const current = getCoreState(ctx);
	if (
		input.frame.error === undefined &&
		current.lifecycle === "ready" &&
		current.frame === input.frame &&
		input.generation === ctx.generation
	) {
		retainPreparedOutputs(ctx, {
			prepared: input.prepared ?? input.frame,
		});
	}
}

/** Returns a fresh retained destination for blocking fast-path reuse while its window is open. */
export function findFreshDestinationOutputs(
	ctx: ClientCtx,
	destination: string,
): PreparedPage | undefined {
	const retained = ctx.routeCache.destinations.get(destination);
	if (retained === undefined || retained.kind !== "fresh") {
		return undefined;
	}
	if (
		readRetentionWindow({
			expiresAt: retained.freshUntil,
			now: ctx.runtime.monotonicTimeMillis(),
			generation: ctx.generation,
			readGeneration: retained.prepared.generation,
		}).kind === "stale"
	) {
		ctx.routeCache.destinations.remove(destination);
		return undefined;
	}
	return retained.prepared;
}

export function checkSelectedPage(
	selection: PageSelection,
	page: Pick<PreparedPage, "destination" | "records">,
): boolean {
	return (
		selection.destinations.has(page.destination) ||
		page.records.some((record) => selection.patterns.has(record.pattern))
	);
}

// In-flight destination prefetch coordination

function updatePrefetchState(ctx: ClientCtx): void {
	const preparing = [...ctx.routeCache.inflight.values()]
		.filter((entry) => {
			return (
				entry.state.kind === "inflight" &&
				(entry.state.phase === "starting" ||
					entry.state.phase === "preparing")
			);
		})
		.map((entry) => {
			return { href: entry.href };
		});
	const current = getCoreState(ctx).prefetches;
	if (
		current.length === preparing.length &&
		current.every((item, index) => item.href === preparing[index]?.href)
	) {
		return;
	}
	patchState(ctx, { prefetches: preparing });
}

function settleObservers(
	observers: Set<PrefetchObserver>,
	exit: PrefetchExit,
): void {
	const pendingObservers = [...observers];
	for (const observer of pendingObservers) {
		observers.delete(observer);
		observer.resolve(exit);
	}
}

/** Transfers preparation ownership before publishing or invoking cleanup. */
function endInflightEntry(
	ctx: ClientCtx,
	entry: InflightDestinationEntry,
	exit: PrefetchEnd,
): Preparation | undefined {
	const state = entry.state;
	if (state.kind === "ended") {
		return undefined;
	}
	const ended = endInflightPrefetch(state, exit);
	entry.state = ended;
	if (ctx.routeCache.inflight.get(entry.destination) === entry) {
		ctx.routeCache.inflight.delete(entry.destination);
	}
	const preparation =
		state.phase === "starting" ? undefined : state.preparation;
	const takenByNav =
		Exit.isSuccess(ended.exit) && ended.exit.value.kind === "taken-by-nav";
	if (!takenByNav && preparation !== undefined) {
		closeScope(preparation.scope);
	}
	closeScope(state.scope);
	settleObservers(state.observers, ended.exit);
	updatePrefetchState(ctx);
	return preparation;
}

/** Retires all in-flight preparations, retained destinations, and cached per-layer entries. */
export function retireAllRouteCache(ctx: ClientCtx): void {
	ctx.routeCache.destinations.clear();
	ctx.routeCache.layers.clear();
	const entries = [...ctx.routeCache.inflight.values()];
	for (const entry of entries) {
		endInflightEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
	}
}

/** Records a page build-skew response, retires all route caches, and clears authorized immediate packs. */
export function recordBuildSkewAndRetire(
	ctx: ClientCtx,
	skew: BuildSkew,
): void {
	reportBuildSkew(ctx, skew);
	retireAllRouteCache(ctx);
	ctx.immediatePacks.clear();
}

/** Evicts matching in-flight prefetches, retained destinations, and per-layer cache entries. */
export function evictRouteCacheSelection(
	ctx: ClientCtx,
	selection: PageSelection,
): void {
	for (const entry of Array.from(ctx.routeCache.inflight.values())) {
		if (
			selection.destinations.has(entry.destination) ||
			(entry.routes.kind === "received" &&
				entry.routes.records.some((record) =>
					selection.patterns.has(record.pattern),
				))
		) {
			endInflightEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		} else if (entry.routes.kind === "pending") {
			for (const pattern of selection.patterns) {
				entry.routes.excluded.add(pattern);
			}
		}
	}
	for (const [
		destination,
		retained,
	] of ctx.routeCache.destinations.entries()) {
		if (
			retained.kind !== "ended" &&
			checkSelectedPage(selection, retained.prepared)
		) {
			ctx.routeCache.destinations.remove(destination);
		}
	}
	for (const [layerKey, cached] of ctx.routeCache.layers.entries()) {
		if (
			cached.kind !== "ended" &&
			(selection.destinations.has(cached.data.destination) ||
				selection.patterns.has(cached.data.pattern))
		) {
			ctx.routeCache.layers.remove(layerKey);
		}
	}
}

function retireUnheldEntries(
	ctx: ClientCtx,
	keep: InflightDestinationEntry,
): void {
	const entries = [...ctx.routeCache.inflight.values()];
	for (const entry of entries) {
		if (
			entry !== keep &&
			entry.state.kind === "inflight" &&
			entry.state.handles.size === 0
		) {
			endInflightEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		}
	}
}

function openInflightEntry(
	ctx: ClientCtx,
	url: URL,
	handle: object,
): InflightDestinationEntry {
	const starting: Extract<
		InflightPrefetchState,
		{ readonly kind: "inflight"; readonly phase: "starting" }
	> = {
		kind: "inflight",
		phase: "starting",
		scope: Scope.forkUnsafe(ctx.scope, "sequential"),
		handles: new Set([handle]),
		observers: new Set(),
	};
	const entry: InflightDestinationEntry = {
		destination: readDestination(url),
		href: url.href,
		state: starting,
		routes: { kind: "pending", excluded: new Set() },
	};
	ctx.routeCache.inflight.set(entry.destination, entry);
	retireUnheldEntries(ctx, entry);
	if (entry.state.kind === "ended") {
		return entry;
	}
	const preparation = startPreparation(ctx, {
		url,
		requestKind: "prefetch",
		historyState: undefined,
		mayPrestartLoaders: true,
		acceptRoutes: (records) => {
			const pending = entry.routes;
			entry.routes = { kind: "received", records };
			if (
				pending.kind === "pending" &&
				records.some((record) => pending.excluded.has(record.pattern))
			) {
				endInflightEntry(
					ctx,
					entry,
					Exit.succeed({ kind: "superseded" }),
				);
				return false;
			}
			return true;
		},
	});
	if (entry.state !== starting || checkScopeClosed(starting.scope)) {
		closeScope(preparation.scope);
		if (entry.state === starting) {
			endInflightEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
		}
		return entry;
	}
	entry.state = transitionInflightPrefetch(starting, {
		kind: "start",
		preparation,
	});
	updatePrefetchState(ctx);
	ctx.runtime.forkInScope(
		starting.scope,
		Effect.map(preparation.ready, (ready) => {
			const state = entry.state;
			if (
				!ready ||
				state.kind !== "inflight" ||
				state.phase !== "preparing"
			) {
				return;
			}
			entry.state = transitionInflightPrefetch(state, { kind: "ready" });
			updatePrefetchState(ctx);
			settleObservers(state.observers, Exit.succeed({ kind: "ready" }));
		}),
	);
	ctx.runtime.forkInScope(
		starting.scope,
		Effect.map(preparation.outcome, (outcome) => {
			if (entry.state.kind === "ended") {
				return;
			}
			if (outcome.kind === "prepared") {
				retainPreparedOutputs(ctx, { prepared: outcome });
				return;
			}
			endInflightEntry(
				ctx,
				entry,
				outcome.kind === "aborted"
					? Exit.succeed({ kind: "superseded" })
					: Exit.fail(
							new PrefetchError({
								reason: "failed",
								msg: "Prefetch preparation failed.",
								cause: outcome,
							}),
						),
			);
			if (outcome.kind === "build-skew") {
				recordBuildSkewAndRetire(ctx, outcome.skew);
			}
		}),
	);
	return entry;
}

function releaseHandle(
	ctx: ClientCtx,
	entry: InflightDestinationEntry,
	handle: object,
): void {
	const state = entry.state;
	if (state.kind === "ended") {
		return;
	}
	state.handles.delete(handle);
	switch (decideInflightRelease(state)) {
		case "unchanged":
			return;
		case "retire":
			endInflightEntry(ctx, entry, Exit.succeed({ kind: "superseded" }));
			return;
		case "keep":
			retireUnheldEntries(ctx, entry);
	}
}

function acquireInflightEntry(
	ctx: ClientCtx,
	url: URL,
	handle: object,
): InflightDestinationEntry {
	const entry = ctx.routeCache.inflight.get(readDestination(url));
	if (entry === undefined || entry.state.kind === "ended") {
		return openInflightEntry(ctx, url, handle);
	}
	entry.state.handles.add(handle);
	return entry;
}

function checkDestinationActiveOrCommitted(ctx: ClientCtx, url: URL): boolean {
	const destination = readDestination(url);
	const frame = getCoreState(ctx).frame;
	if (
		frame !== undefined &&
		(destination === frame.destination ||
			checkOnlyClientOnlySearchChanged({
				currentUrl: new URL(frame.href),
				nextUrl: url,
				clientOnlySearchShapes: frame.clientOnlySearchShapes,
			}))
	) {
		return true;
	}
	const candidate = getActiveCandidate(ctx);
	return (
		candidate !== undefined &&
		destination === readDestination(new URL(candidate.intent.href))
	);
}

/** Prepares a destination as an interruptible Effect; interruption releases caller ownership. */
export function prefetchDestinationEffect(
	ctx: ClientCtx,
	input: { readonly url: URL },
): Effect.Effect<PrefetchResult, PrefetchError> {
	return Effect.callback<PrefetchResult, PrefetchError>((resume) => {
		const coreState = getCoreState(ctx);
		if (coreState.lifecycle !== "ready" || coreState.frame === undefined) {
			resume(Effect.interrupt);
			return;
		}
		if (checkDestinationActiveOrCommitted(ctx, input.url)) {
			resume(Effect.succeed({ kind: "not-needed" }));
			return;
		}
		const handle = {};
		const entry = acquireInflightEntry(ctx, input.url, handle);
		const active = entry.state;
		if (active.kind === "ended") {
			resume(active.exit);
			return;
		}
		const scope = Scope.forkUnsafe(active.scope, "sequential");
		const observers = active.observers;
		type CallerState =
			| { readonly kind: "pending" }
			| { readonly kind: "keeping"; readonly keepers: Set<object> }
			| { readonly kind: "ended" };
		let state: CallerState = { kind: "pending" };

		function finish(exit: PrefetchExit): void {
			const previous = state;
			if (previous.kind === "ended") {
				return;
			}
			state = { kind: "ended" };
			observers.delete(observer);
			if (previous.kind === "keeping") {
				previous.keepers.delete(handle);
			}
			closeScope(scope);
			if (previous.kind === "pending") {
				resume(exit);
			}
		}

		const observer: PrefetchObserver = {
			resolve(exit) {
				if (state.kind !== "pending") {
					return;
				}
				if (!Exit.isSuccess(exit) || exit.value.kind !== "ready") {
					finish(exit);
					return;
				}
				const current = entry.state;
				if (current.kind !== "inflight" || current.phase !== "ready") {
					finish(
						current.kind === "ended"
							? current.exit
							: Exit.succeed({ kind: "superseded" }),
					);
					return;
				}
				const { keepers } = current;
				keepers.add(handle);
				state = { kind: "keeping", keepers };
				releaseHandle(ctx, entry, handle);
				resume(Effect.succeed({ kind: "ready" }));
			},
		};

		addSyncFinalizer(scope, () => {
			finish(
				getCoreState(ctx).lifecycle === "disposed"
					? Exit.interrupt()
					: entry.state.kind === "ended"
						? entry.state.exit
						: Exit.succeed({ kind: "superseded" }),
			);
		});

		if (checkScopeClosed(scope)) {
			return;
		}
		if (entry.state.kind === "inflight" && entry.state.phase === "ready") {
			observer.resolve(Exit.succeed({ kind: "ready" }));
		} else if (entry.state.kind === "ended") {
			finish(entry.state.exit);
		} else {
			entry.state.observers.add(observer);
		}

		return Effect.sync(() => {
			const previous = state;
			finish(Exit.interrupt());
			if (previous.kind === "pending") {
				releaseHandle(ctx, entry, handle);
			} else if (
				previous.kind === "keeping" &&
				decideInflightRelease(entry.state) === "retire"
			) {
				endInflightEntry(
					ctx,
					entry,
					Exit.succeed({ kind: "superseded" }),
				);
			}
		});
	});
}

/**
 * Holds speculative work until the returned function releases its ownership.
 * Skips destinations that are already committed or actively being navigated to.
 */
export function holdPrefetch(ctx: ClientCtx, url: URL): () => void {
	const coreState = getCoreState(ctx);
	if (
		coreState.lifecycle !== "ready" ||
		coreState.frame === undefined ||
		checkDestinationActiveOrCommitted(ctx, url)
	) {
		return () => undefined;
	}
	const handle = {};
	const entry = acquireInflightEntry(ctx, url, handle);
	let ownership: "held" | "released" = "held";
	return () => {
		if (ownership === "released") {
			return;
		}
		ownership = "released";
		releaseHandle(ctx, entry, handle);
	};
}

/**
 * Holds an already-active prefetch for `destination` without starting a new
 * request, returning a release function when a live entry exists.
 */
export function holdExistingPrefetch(
	ctx: ClientCtx,
	destination: string,
): (() => void) | undefined {
	const entry = ctx.routeCache.inflight.get(destination);
	if (entry === undefined || entry.state.kind === "ended") {
		return undefined;
	}
	const handle = {};
	entry.state.handles.add(handle);
	let ownership: "held" | "released" = "held";
	return () => {
		if (ownership === "released") {
			return;
		}
		ownership = "released";
		releaseHandle(ctx, entry, handle);
	};
}

/** Transfers preparation ownership to navigation and ends prefetch observers. */
export function takePrefetchForNav(
	ctx: ClientCtx,
	destination: string,
): { readonly preparation: Preparation } | undefined {
	const entry = ctx.routeCache.inflight.get(destination);
	if (entry === undefined) {
		return undefined;
	}
	const preparation = endInflightEntry(
		ctx,
		entry,
		Exit.succeed({ kind: "taken-by-nav" }),
	);
	return preparation === undefined ? undefined : { preparation };
}
