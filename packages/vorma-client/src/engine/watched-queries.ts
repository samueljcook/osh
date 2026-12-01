import {
	callWithResult,
	createErrorResult,
	createSuccessResult,
	type Result,
} from "primitives-ts/results";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import { createRandomId } from "../dom/random-id.js";
import type {
	QueryApiEndpointCall,
	RawApiEndpointCall,
} from "../protocol/generated-types.js";
import type {
	ApiEndpointCallResult,
	MutationResult,
	WatchedQuery,
	WatchedQueryState,
	WatchQueryOptions,
} from "../protocol/results.js";
import { awaitBoot } from "./client.js";
import type { ClientCtx, QueryRuntime } from "./ctx.js";
import { buildEndpointRequest, callApiEndpointRaw } from "./endpoints.js";
import { acknowledgeQuery, releaseQuery } from "./freshness.js";
import { applyFreshness } from "./revalidation.js";
import { createSharedHold, type SharedResourceHandle } from "./runtime.js";
import { createSyncStore } from "./sync-store.js";

/*
A watched query is a read of a query endpoint that stays current while
something watches it. Watchers share in-flight requests when method, URL, body,
request options, caller signal, and work-indicator preference match. When
`options.staleTimeMillis` is positive, settled answers are cached on
`ctx.queryCache` (LRU-bounded) so new watchers reuse fresh answers without a
network request and serve stale cached answers while revalidating in the
background.
*/

const MAX_CACHED_QUERIES = 64;

type SharedFetch = {
	readonly epoch: number;
	readonly pattern: string;
	retainAnswer: boolean;
	readonly options: {
		readonly requestOptions: object;
		readonly signal: AbortSignal | undefined;
		readonly skipWorkIndicator: boolean;
	};
	readonly promise: Promise<ApiEndpointCallResult | MutationResult>;
	readonly forget: () => void;
	readonly sharedRequest: SharedResourceHandle;
};

function getSharedFetches(ctx: ClientCtx): Map<string, Set<SharedFetch>> {
	return ctx.sharedQueryFetches as Map<string, Set<SharedFetch>>;
}

function canonicalizeForKey(
	value: unknown,
	seen: WeakSet<object>,
): Result<unknown, undefined> {
	if (
		value === null ||
		typeof value === "string" ||
		typeof value === "number" ||
		typeof value === "boolean" ||
		value === undefined
	) {
		return createSuccessResult(value);
	}
	if (typeof value !== "object" || seen.has(value)) {
		return createErrorResult(undefined);
	}
	seen.add(value);
	if (Array.isArray(value)) {
		const items: Array<unknown> = [];
		for (const item of value) {
			const normalized = canonicalizeForKey(item, seen);
			if (normalized.kind === "error") {
				seen.delete(value);
				return normalized;
			}
			items.push(normalized.value);
		}
		seen.delete(value);
		return createSuccessResult(items);
	}
	const proto = Object.getPrototypeOf(value);
	if (proto !== Object.prototype && proto !== null) {
		seen.delete(value);
		return createErrorResult(undefined);
	}
	const sorted: Record<string, unknown> = {};
	for (const key of Object.keys(value).sort()) {
		const entry = (value as Record<string, unknown>)[key];
		if (entry !== undefined) {
			const normalized = canonicalizeForKey(entry, seen);
			if (normalized.kind === "error") {
				seen.delete(value);
				return normalized;
			}
			sorted[key] = normalized.value;
		}
	}
	seen.delete(value);
	return createSuccessResult(sorted);
}

function checkPositiveStaleTime(
	staleTimeMillis: number | undefined,
): staleTimeMillis is number {
	return (
		staleTimeMillis !== undefined &&
		Number.isFinite(staleTimeMillis) &&
		staleTimeMillis > 0
	);
}

function prepareQuery(ctx: ClientCtx, call: RawApiEndpointCall) {
	const built = buildEndpointRequest(ctx, call);
	const requestOptions = {
		...call.requestOptions,
		headers:
			built.kind === "ok"
				? Object.fromEntries(
						Array.from(
							built.value.request.headers,
							([name, value]): readonly [string, string] => {
								return [name.toLowerCase(), value];
							},
						).sort(([left], [right]) =>
							left < right ? -1 : left > right ? 1 : 0,
						),
					)
				: {},
	};
	const method = call.method.toUpperCase();
	const key =
		built.kind === "ok" &&
		call.supersedeKey === undefined &&
		(method === "GET" || built.value.bodyKey !== undefined)
			? JSON.stringify([
					call.pattern,
					method,
					built.value.href,
					built.value.bodyKey,
				])
			: undefined;
	let cacheKey: string | undefined;
	if (key !== undefined && built.kind === "ok") {
		const normalizedOptions = canonicalizeForKey(
			requestOptions,
			new WeakSet(),
		);
		if (normalizedOptions.kind === "ok") {
			const serialized = callWithResult(() => {
				return JSON.stringify([
					call.pattern,
					method,
					built.value.href,
					built.value.bodyKey,
					normalizedOptions.value,
				]);
			});
			if (serialized.kind === "ok") {
				cacheKey = serialized.value;
			}
		}
	}
	return { built, key, cacheKey, requestOptions };
}

function recordQueryCache(input: {
	readonly ctx: ClientCtx;
	readonly key: string;
	readonly pattern: string;
	readonly result: ApiEndpointCallResult;
	readonly requestOptions: object;
	readonly epoch: number;
	readonly generation: number;
}): void {
	if (
		input.result.kind !== "success" &&
		input.result.kind !== "declared-error"
	) {
		return;
	}
	if (
		input.ctx.generation !== input.generation ||
		input.ctx.freshness.epoch !== input.epoch
	) {
		return;
	}
	input.ctx.queryCache.delete(input.key);
	input.ctx.queryCache.set(input.key, {
		pattern: input.pattern,
		result: input.result,
		requestOptions: input.requestOptions,
		settledAt: input.ctx.runtime.currentTimeMillis(),
		generation: input.generation,
		epoch: input.epoch,
	});
	while (input.ctx.queryCache.size > MAX_CACHED_QUERIES) {
		const oldest = input.ctx.queryCache.keys().next();
		if (oldest.done) {
			break;
		}
		input.ctx.queryCache.delete(oldest.value);
	}
}

/** Evicts cached query answers matching any of the given endpoint patterns. */
export function evictQueryCache(
	ctx: ClientCtx,
	patterns: ReadonlyArray<string>,
): void {
	const patternSet = new Set(patterns);
	for (const [key, entry] of Array.from(ctx.queryCache.entries())) {
		if (patternSet.has(entry.pattern)) {
			ctx.queryCache.delete(key);
		}
	}
	for (const entries of getSharedFetches(ctx).values()) {
		for (const fetch of entries) {
			if (patternSet.has(fetch.pattern)) {
				fetch.forget();
			}
		}
	}
}

function lookupQueryCache(input: {
	readonly ctx: ClientCtx;
	readonly key: string | undefined;
	readonly staleTimeMillis: number | undefined;
	readonly requestOptions: object;
}):
	| { readonly kind: "miss" }
	| { readonly kind: "fresh"; readonly result: ApiEndpointCallResult }
	| { readonly kind: "stale"; readonly result: ApiEndpointCallResult } {
	if (
		input.key === undefined ||
		input.staleTimeMillis === undefined ||
		!(Number.isFinite(input.staleTimeMillis) && input.staleTimeMillis > 0)
	) {
		return { kind: "miss" };
	}
	const cached = input.ctx.queryCache.get(input.key);
	if (
		cached === undefined ||
		!compareValuesForStructuralEquality({
			left: cached.requestOptions,
			right: input.requestOptions,
		})
	) {
		return { kind: "miss" };
	}
	if (cached.generation !== input.ctx.generation) {
		input.ctx.queryCache.delete(input.key);
		return { kind: "miss" };
	}
	// Refresh LRU recency.
	input.ctx.queryCache.delete(input.key);
	input.ctx.queryCache.set(input.key, cached);
	const isFresh =
		cached.epoch === input.ctx.freshness.epoch &&
		input.ctx.runtime.currentTimeMillis() - cached.settledAt <
			input.staleTimeMillis;
	return isFresh
		? { kind: "fresh", result: cached.result }
		: { kind: "stale", result: cached.result };
}

/** Acquires a request before its dispatch or any notification can call application code. */
function holdQueryFetch(
	ctx: ClientCtx,
	call: RawApiEndpointCall,
	prepared: ReturnType<typeof prepareQuery>,
	retainAnswer: boolean,
) {
	const { built, key, cacheKey, requestOptions } = prepared;
	const options = {
		requestOptions,
		signal: call.signal,
		skipWorkIndicator: call.skipWorkIndicator === true,
	};
	const sharedMap = getSharedFetches(ctx);
	const bucket = key === undefined ? undefined : sharedMap.get(key);
	for (const fetch of bucket ?? []) {
		if (
			fetch.epoch !== ctx.freshness.epoch ||
			!compareValuesForStructuralEquality({
				left: fetch.options,
				right: options,
			})
		) {
			continue;
		}
		const hold = fetch.sharedRequest.hold();
		if (hold.kind === "held") {
			fetch.retainAnswer ||= retainAnswer;
			return {
				promise: fetch.promise,
				release: hold.release,
				key,
				enableRetention: () => {
					if (cacheKey !== undefined) {
						fetch.retainAnswer = true;
					}
				},
			};
		}
	}
	const controller = new AbortController();
	const entries = bucket ?? new Set<SharedFetch>();
	const { resource: sharedRequest, releaseCreatorHold } = createSharedHold({
		disposeFn: () => {
			created.forget();
			controller.abort();
		},
	});
	const fetchEpoch = ctx.freshness.epoch;
	const fetchGeneration = ctx.generation;
	const created: SharedFetch = {
		epoch: fetchEpoch,
		pattern: call.pattern,
		retainAnswer,
		options,
		sharedRequest,
		forget: () => {
			entries.delete(created);
			if (
				key !== undefined &&
				entries.size === 0 &&
				sharedMap.get(key) === entries
			) {
				sharedMap.delete(key);
			}
		},
		promise: Promise.resolve().then(() => {
			return callApiEndpointRaw(
				ctx,
				{
					...call,
					signal:
						call.signal === undefined
							? controller.signal
							: AbortSignal.any([call.signal, controller.signal]),
				},
				{ endsWithGeneration: false, builtRequest: built },
			);
		}),
	};
	if (key !== undefined) {
		entries.add(created);
		sharedMap.set(key, entries);
	}
	void created.promise.then((settled) => {
		if (
			cacheKey !== undefined &&
			created.retainAnswer &&
			entries.has(created)
		) {
			recordQueryCache({
				ctx,
				key: cacheKey,
				pattern: call.pattern,
				result: settled as ApiEndpointCallResult,
				requestOptions,
				epoch: fetchEpoch,
				generation: fetchGeneration,
			});
		}
		created.sharedRequest.endWithoutDisposal();
		created.forget();
	});
	return {
		promise: created.promise,
		release: releaseCreatorHold,
		key,
		enableRetention: () => {
			if (cacheKey !== undefined) {
				created.retainAnswer = true;
			}
		},
	};
}

type QueryIdentity = Omit<RawApiEndpointCall, "signal">;

function toQueryIdentity(call: QueryApiEndpointCall): QueryIdentity {
	const { signal: _signal, ...identity } = call as RawApiEndpointCall;
	return identity;
}

function checkFreshAnswer(
	result: ApiEndpointCallResult | MutationResult,
): boolean {
	return (
		result.kind === "success" ||
		result.kind === "declared-error" ||
		result.kind === "rejection" ||
		result.kind === "redirect"
	);
}

export function watchQuery(
	ctx: ClientCtx,
	initialCall: QueryApiEndpointCall | undefined,
	options?: WatchQueryOptions,
): WatchedQuery {
	type HeldFetch = ReturnType<typeof holdQueryFetch>;
	type ActiveWatchFields = {
		readonly token: symbol;
		readonly call: QueryIdentity;
		readonly callerSignal: AbortSignal | undefined;
		readonly result: WatchedQueryState["result"];
	};
	type WatchState =
		| { readonly kind: "disabled" }
		| ({ readonly kind: "idle" } & ActiveWatchFields)
		| ({ readonly kind: "waiting-boot" } & ActiveWatchFields)
		| ({ readonly kind: "acquiring" } & ActiveWatchFields)
		| ({
				readonly kind: "fetching";
				readonly held: HeldFetch;
				readonly sequence: number;
		  } & ActiveWatchFields)
		| {
				readonly kind: "stopped";
				readonly result: WatchedQueryState["result"];
		  };
	let watchOptions = options;
	let state: WatchState =
		initialCall === undefined
			? { kind: "disabled" }
			: {
					kind: "idle",
					token: Symbol(),
					call: toQueryIdentity(initialCall),
					callerSignal: initialCall.signal,
					result: undefined,
				};
	const snapshots = createSyncStore<WatchedQueryState>({
		initialValue: { result: undefined, isFetching: false },
		compareValuesForEqualityFn: ({ left, right }) => {
			return (
				left.result === right.result &&
				left.isFetching === right.isFetching
			);
		},
		onListenerErrorFn: (cause) =>
			console.error("A Vorma watched query listener failed.", cause),
	});
	const id = createRandomId();

	function publish(): void {
		snapshots.setValue({
			result: state.kind === "disabled" ? undefined : state.result,
			isFetching:
				state.kind === "waiting-boot" ||
				state.kind === "acquiring" ||
				state.kind === "fetching",
		});
	}

	function checkFetching(): boolean {
		return state.kind === "fetching";
	}

	function startFetch(forceNetwork: boolean): boolean {
		const previous = state;
		if (previous.kind === "stopped") {
			return false;
		}
		if (previous.kind === "disabled") {
			publish();
			return false;
		}
		const token = Symbol();
		const { call } = previous;
		state = {
			kind: "acquiring",
			token,
			call,
			callerSignal: previous.callerSignal,
			result: previous.result,
		};
		if (previous.kind === "fetching") {
			previous.held.release();
		}
		if (state.kind !== "acquiring" || state.token !== token) {
			return checkFetching();
		}
		const lifecycle = ctx.state.getValue().lifecycle;
		if (lifecycle === "pre-boot" || lifecycle === "booting") {
			state = {
				kind: "waiting-boot",
				token,
				call,
				callerSignal: state.callerSignal,
				result: state.result,
			};
			publish();
			void awaitBoot(ctx).then((committed) => {
				if (state.kind !== "waiting-boot" || state.token !== token) {
					return;
				}
				if (committed) {
					startFetch(forceNetwork);
				} else {
					state = {
						kind: "idle",
						token: Symbol(),
						call,
						callerSignal: state.callerSignal,
						result: { kind: "client-disposed" },
					};
					publish();
				}
			});
			return false;
		}
		if (lifecycle !== "ready") {
			state = {
				kind: "idle",
				token: Symbol(),
				call,
				callerSignal: state.callerSignal,
				result: { kind: "client-disposed" },
			};
			publish();
			return false;
		}
		const prepared = prepareQuery(ctx, call);
		const staleTimeMillis = watchOptions?.staleTimeMillis;
		const retainAnswer =
			prepared.cacheKey !== undefined &&
			checkPositiveStaleTime(staleTimeMillis);
		if (!forceNetwork && retainAnswer && !state.callerSignal?.aborted) {
			const cached = lookupQueryCache({
				ctx,
				key: prepared.cacheKey,
				requestOptions: prepared.requestOptions,
				staleTimeMillis,
			});
			if (cached.kind === "fresh") {
				state = {
					kind: "idle",
					token,
					call,
					callerSignal: state.callerSignal,
					result: cached.result,
				};
				publish();
				return false;
			}
			if (
				cached.kind === "stale" &&
				watchOptions?.staleWhileRevalidate !== false
			) {
				state = {
					...state,
					result: cached.result,
				};
			}
		}
		const sequence = ++ctx.lastSequence;
		const signal = state.callerSignal;
		const held = holdQueryFetch(
			ctx,
			signal === undefined ? call : { ...call, signal },
			prepared,
			retainAnswer,
		);
		if (state.kind !== "acquiring" || state.token !== token) {
			held.release();
			return checkFetching();
		}
		state = {
			kind: "fetching",
			token,
			call,
			callerSignal: state.callerSignal,
			result: state.result,
			held,
			sequence,
		};
		void held.promise.then((answer) => {
			if (state.kind !== "fetching" || state.token !== token) {
				return;
			}
			const settledToken = Symbol();
			const nextResult =
				answer.kind !== "aborted" && answer.kind !== "superseded"
					? (answer as ApiEndpointCallResult)
					: state.result;
			state = {
				kind: "idle",
				token: settledToken,
				call,
				callerSignal: state.callerSignal,
				result: nextResult,
			};
			held.release();
			publish();
			if (
				state.kind !== "idle" ||
				state.token !== settledToken ||
				answer.kind === "client-disposed"
			) {
				return;
			}
			if (answer.kind === "superseded" || answer.kind === "aborted") {
				applyFreshness(ctx, releaseQuery(ctx.freshness, id));
				return;
			}
			applyFreshness(
				ctx,
				acknowledgeQuery(ctx.freshness, {
					id,
					sequence,
					success: checkFreshAnswer(answer),
					cause: answer,
				}),
			);
		});
		publish();
		return checkFetching();
	}

	const runtime: QueryRuntime = {
		id,
		getPattern: () => {
			return state.kind === "disabled" || state.kind === "stopped"
				? undefined
				: state.call.pattern;
		},
		fetchForDemand: () => startFetch(true),
		stopWatching: stop,
	};
	function stop(): void {
		const previous = state;
		if (previous.kind === "stopped") {
			return;
		}
		state = {
			kind: "stopped",
			result: previous.kind === "disabled" ? undefined : previous.result,
		};
		ctx.watchedQueries.delete(runtime);
		if (previous.kind === "fetching") {
			previous.held.release();
		}
		publish();
		applyFreshness(ctx, releaseQuery(ctx.freshness, id));
	}

	ctx.watchedQueries.add(runtime);
	startFetch(false);
	return {
		getState: snapshots.getValue,
		subscribe: (listener) =>
			snapshots.subscribe((change) => listener(change.value)),
		setCall(next) {
			const previous = state;
			if (previous.kind === "stopped") {
				return;
			}
			const call =
				previous.kind === "disabled" ? undefined : previous.call;
			const nextCall =
				next === undefined ? undefined : toQueryIdentity(next);
			if (
				compareValuesForStructuralEquality({
					left: call,
					right: nextCall,
				})
			) {
				if (
					previous.kind !== "disabled" &&
					previous.callerSignal !== next?.signal
				) {
					state = { ...previous, callerSignal: next?.signal };
				}
				return;
			}
			if (next === undefined || nextCall === undefined) {
				state = { kind: "disabled" };
				if (previous.kind === "fetching") {
					previous.held.release();
				}
				if (state.kind === "disabled") {
					startFetch(false);
				}
				if (call !== undefined) {
					applyFreshness(ctx, releaseQuery(ctx.freshness, id));
				}
				return;
			}
			const token = Symbol();
			state = {
				kind: "idle",
				token,
				call: nextCall,
				callerSignal: next.signal,
				result:
					previous.kind === "disabled" ? undefined : previous.result,
			};
			if (previous.kind === "fetching") {
				previous.held.release();
			}
			if (state.kind === "idle" && state.token === token) {
				startFetch(false);
			}
		},
		setOptions(nextOptions) {
			watchOptions = nextOptions;
			if (
				state.kind === "fetching" &&
				checkPositiveStaleTime(nextOptions?.staleTimeMillis)
			) {
				state.held.enableRetention();
			}
		},
		refetch: () => {
			startFetch(true);
		},
		stop,
	};
}
