import * as Cause from "effect/Cause";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import * as Atom from "effect/reactivity/Atom";
import * as Result from "effect/Result";
import { compareValuesForStructuralEquality } from "primitives-ts/value-comparison";
import type {
	QueryApiEndpointCall,
	RawApiEndpointCall,
	RejectUndeclaredOptions,
} from "../protocol/generated-types.ts";
import { checkPlainObject } from "../protocol/search.ts";
import {
	applicationContextsAtom,
	endpointRefreshEpochFamily,
	refreshEpochAtom,
	writableRefreshEpochAtom,
} from "./atoms.ts";
import { VormaInternalCtx } from "./coordinator.ts";
import type {
	ActiveQueryHandle,
	CachedQueryAnswer,
	ClientCtx,
	RevalidationExit,
	SharedQueryFetch,
} from "./ctx.ts";
import type { BuiltRequest } from "./endpoints.ts";
import {
	buildEndpointRequest,
	callApiEndpointEffect,
	setCallState,
} from "./endpoints.ts";
import type { QueryEndpointError } from "./errors.ts";
import {
	ClientUnavailableError,
	InvalidEndpointInputError,
	RevalidationError,
} from "./errors.ts";
import { getCoreState } from "./state.ts";
import type {
	ApiEndpointCallId,
	QueryAtomOptions,
	QueryEndpointSuccess,
	RevalidationResult,
} from "./types.ts";

/*
Reactive query atoms built on `effect/reactivity` (`Atom` + `AsyncResult`).
Active queries share in-flight requests and `staleTimeMillis` caches on
`ClientCtx`, react to global `refreshEpochAtom` and per-endpoint
`endpointRefreshEpochFamily`, and settle freshness acknowledgments
deterministically so that revalidation and post-mutation refreshes wait for
active queries to finish.
*/

function validateStaleTimeMillis(
	staleTimeMillis: number | undefined,
): Result.Result<number, InvalidEndpointInputError> {
	if (staleTimeMillis === undefined) {
		return Result.succeed(0);
	}
	if (
		staleTimeMillis === Number.POSITIVE_INFINITY ||
		(Number.isFinite(staleTimeMillis) && staleTimeMillis >= 0)
	) {
		return Result.succeed(staleTimeMillis);
	}
	return Result.fail(
		new InvalidEndpointInputError({
			msg: `Query staleTimeMillis must be 0 or greater (or Infinity), got ${String(staleTimeMillis)}.`,
		}),
	);
}

function canonicalizeForKey(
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
			const normalized = canonicalizeForKey(item, seen);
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
			const normalized = canonicalizeForKey(entry, seen);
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

function normalizeQueryCacheIdentity(
	ctx: ClientCtx,
	call: RawApiEndpointCall,
): {
	readonly cacheKey: string | undefined;
	readonly builtRequest: Result.Result<BuiltRequest, string> | undefined;
} {
	if (getCoreState(ctx).lifecycle !== "ready") {
		return { cacheKey: undefined, builtRequest: undefined };
	}
	const built = buildEndpointRequest(ctx, call);
	if (Result.isFailure(built)) {
		return { cacheKey: undefined, builtRequest: built };
	}
	const { request, href, bodyKey } = built.success;
	if (
		call.supersedeKey !== undefined ||
		(request.method !== "GET" &&
			request.method !== "HEAD" &&
			(call.formInput !== undefined || bodyKey === undefined))
	) {
		return { cacheKey: undefined, builtRequest: built };
	}
	const requestOptions = {
		...call.requestOptions,
		headers: Object.fromEntries(
			Array.from(
				request.headers,
				([name, value]): readonly [string, string] => {
					return [name.toLowerCase(), value];
				},
			).sort(([left], [right]) =>
				left < right ? -1 : left > right ? 1 : 0,
			),
		),
	};
	const normalizedOptions = canonicalizeForKey(requestOptions, new WeakSet());
	if (Result.isFailure(normalizedOptions)) {
		return { cacheKey: undefined, builtRequest: built };
	}
	const serialized = Result.try(() => {
		return JSON.stringify([
			call.pattern,
			request.method,
			href,
			bodyKey,
			normalizedOptions.success,
		]);
	});
	if (Result.isFailure(serialized)) {
		return { cacheKey: undefined, builtRequest: built };
	}
	return {
		cacheKey: serialized.success,
		builtRequest: built,
	};
}

function getEndpointCacheEpoch(ctx: ClientCtx, pattern: string): number {
	return ctx.endpointCacheEpochs.get(pattern) ?? 0;
}

function readFreshCachedExit(input: {
	readonly ctx: ClientCtx;
	readonly cacheKey: string;
	readonly staleTimeMillis: number;
	readonly minEpoch: number;
	readonly cacheEpoch: number;
}): Exit.Exit<QueryEndpointSuccess, QueryEndpointError> | undefined {
	if (input.staleTimeMillis <= 0) {
		return undefined;
	}
	const cached = input.ctx.queryCache.get(input.cacheKey);
	if (cached === undefined) {
		return undefined;
	}
	const now = input.ctx.runtime.monotonicTimeMillis();
	if (
		cached.generation !== input.ctx.generation ||
		cached.epoch < input.minEpoch ||
		cached.cacheEpoch < input.cacheEpoch ||
		now - cached.settledAt >= input.staleTimeMillis
	) {
		return undefined;
	}
	return cached.exit;
}

function writeCachedExit(input: {
	readonly ctx: ClientCtx;
	readonly cacheKey: string;
	readonly pattern: string;
	readonly exit: Exit.Exit<QueryEndpointSuccess, QueryEndpointError>;
	readonly generation: number;
	readonly epoch: number;
	readonly cacheEpoch: number;
	readonly staleTimeMillis: number;
}): void {
	if (
		input.staleTimeMillis <= 0 ||
		input.generation !== input.ctx.generation ||
		input.cacheEpoch < getEndpointCacheEpoch(input.ctx, input.pattern) ||
		!Exit.isSuccess(input.exit)
	) {
		return;
	}
	const entry: CachedQueryAnswer = {
		pattern: input.pattern,
		exit: input.exit,
		settledAt: input.ctx.runtime.monotonicTimeMillis(),
		generation: input.generation,
		epoch: input.epoch,
		cacheEpoch: input.cacheEpoch,
	};
	input.ctx.queryCache.put(input.cacheKey, entry);
}

/** Evicts cached query entries matching any endpoint pattern in `endpoints`. */
export function evictQueryCache(
	ctx: ClientCtx,
	endpoints: ReadonlyArray<string>,
): void {
	const selected = new Set(endpoints);
	for (const pattern of selected) {
		ctx.endpointCacheEpochs.set(
			pattern,
			getEndpointCacheEpoch(ctx, pattern) + 1,
		);
	}
	for (const [key, entry] of ctx.queryCache.entries()) {
		if (selected.has(entry.pattern)) {
			ctx.queryCache.remove(key);
		}
	}
	for (const [shareKey, shared] of ctx.sharedQueryFetches) {
		if (selected.has(shared.pattern)) {
			ctx.sharedQueryFetches.delete(shareKey);
		}
	}
}

/** Bumps global or per-endpoint query refresh epochs in `ctx.registry`. */
export function bumpQueryRefreshEpochs(
	ctx: ClientCtx,
	endpoints?: ReadonlySet<string>,
): number {
	if (getCoreState(ctx).lifecycle === "disposed") {
		return 0;
	}
	if (endpoints === undefined || endpoints.size === 0) {
		const next = ctx.registry.get(writableRefreshEpochAtom) + 1;
		ctx.registry.set(writableRefreshEpochAtom, next);
		return next;
	}
	let maxEpoch = ctx.registry.get(writableRefreshEpochAtom);
	for (const pattern of endpoints) {
		const atom = endpointRefreshEpochFamily(pattern);
		const next = ctx.registry.get(atom) + 1;
		ctx.registry.set(atom, next);
		if (next > maxEpoch) {
			maxEpoch = next;
		}
	}
	return maxEpoch;
}

function exitToRevalidationOutcome(
	exit: Exit.Exit<QueryEndpointSuccess, QueryEndpointError>,
): RevalidationExit {
	if (Exit.isSuccess(exit)) {
		return Exit.succeed({ kind: "revalidated" });
	}
	const failure = Cause.findError(exit.cause);
	if (failure._tag === "Success") {
		const err = failure.success;
		if (err._tag === "BuildSkewError") {
			return Exit.fail(
				new RevalidationError({ reason: "build-skew", cause: err }),
			);
		}
		if (
			err._tag === "DeclaredEndpointError" ||
			err._tag === "EndpointRejectedError" ||
			err._tag === "EndpointSupersededError" ||
			err._tag === "QueryRedirectedError" ||
			err._tag === "InvalidEndpointInputError"
		) {
			return Exit.succeed({ kind: "revalidated" });
		}
		return Exit.fail(
			new RevalidationError({ reason: "query", cause: err }),
		);
	}
	return Exit.succeed({ kind: "revalidated" });
}

function equalsQueryCallOption(
	left: Option.Option<RawApiEndpointCall>,
	right: Option.Option<RawApiEndpointCall>,
): boolean {
	if (Option.isNone(left) || Option.isNone(right)) {
		return Option.isNone(left) && Option.isNone(right);
	}
	return compareValuesForStructuralEquality({
		left: left.value,
		right: right.value,
	});
}

type SharedFetchState =
	| {
			readonly kind: "starting";
			readonly showWorkIndicator: boolean;
	  }
	| {
			readonly kind: "running";
			readonly callId: ApiEndpointCallId;
			readonly showWorkIndicator: boolean;
	  }
	| { readonly kind: "settled" };

/**
 * Creates a read-only `Atom<AsyncResult<QueryEndpointSuccess<Call>, QueryEndpointError<Call> | ClientUnavailableError>>`
 * for a declared query endpoint.
 *
 * Accepts either a static call object or an `Atom<Option<Call>>` (passing
 * `Option.none()` keeps the atom idle at `AsyncResult.initial(false)` without
 * fetching). Composes directly with `Atom.setIdleTTL`, `Atom.keepAlive`,
 * `Atom.swr`, `Atom.family`, `@effect/atom-react`, and `UiAtom.share`.
 */
export function createQueryAtom<const Call extends QueryApiEndpointCall>(
	input:
		| (Call & RejectUndeclaredOptions<Call>)
		| Atom.Atom<Option.Option<Call & RejectUndeclaredOptions<Call>>>,
	options: QueryAtomOptions = {},
): Atom.Atom<
	AsyncResult.AsyncResult<
		QueryEndpointSuccess<Call>,
		QueryEndpointError<Call> | ClientUnavailableError
	>
> {
	const validatedStaleTime = validateStaleTimeMillis(options.staleTimeMillis);
	const staleWhileRevalidate = options.staleWhileRevalidate !== false;
	const stableInputAtom:
		| Atom.Atom<Option.Option<RawApiEndpointCall>>
		| undefined = Atom.isAtom(input)
		? Atom.withEquality(
				Atom.readable((get) =>
					get(input as Atom.Atom<Option.Option<RawApiEndpointCall>>),
				),
				equalsQueryCallOption,
			)
		: undefined;

	// Per-registry tracking of the current active waiter and last resolved query
	// identity for this atom so stale-while-revalidate never leaks data across
	// distinct cache keys.
	const latestWaiters = new WeakMap<
		ClientCtx,
		() => Effect.Effect<RevalidationExit>
	>();
	type PreviousQueryIdentity =
		| { readonly kind: "key"; readonly cacheKey: string }
		| { readonly kind: "static-uncached" };
	const lastIdentityByCtx = new WeakMap<ClientCtx, PreviousQueryIdentity>();

	type QueryAtomResult = AsyncResult.AsyncResult<
		QueryEndpointSuccess<Call>,
		QueryEndpointError<Call> | ClientUnavailableError
	>;

	const queryAtom: Atom.Atom<QueryAtomResult> = Atom.make((get) => {
		if (Result.isFailure(validatedStaleTime)) {
			return AsyncResult.fail<
				QueryEndpointError<Call> | ClientUnavailableError,
				QueryEndpointSuccess<Call>
			>(validatedStaleTime.failure);
		}
		const staleTimeMillis = validatedStaleTime.success;
		const resolvedCall: Option.Option<RawApiEndpointCall> =
			stableInputAtom !== undefined
				? get(stableInputAtom)
				: Option.some(input as RawApiEndpointCall);

		if (Option.isNone(resolvedCall)) {
			return AsyncResult.initial<
				QueryEndpointSuccess<Call>,
				QueryEndpointError<Call> | ClientUnavailableError
			>(false);
		}
		const call = resolvedCall.value;
		const contextsOption = get(applicationContextsAtom);
		if (Option.isNone(contextsOption)) {
			return AsyncResult.fail<
				QueryEndpointError<Call> | ClientUnavailableError,
				QueryEndpointSuccess<Call>
			>(
				new ClientUnavailableError({
					msg: "No mounted Vorma client is available in this AtomRegistry.",
				}),
			);
		}
		const ctx = Context.get(
			contextsOption.value as Context.Context<VormaInternalCtx>,
			VormaInternalCtx,
		);
		const globalEpoch = get(refreshEpochAtom);
		const endpointEpoch = get(endpointRefreshEpochFamily(call.pattern));
		const minEpoch = Math.max(
			globalEpoch,
			endpointEpoch,
			ctx.freshness.epoch,
		);
		const cacheEpoch = getEndpointCacheEpoch(ctx, call.pattern);

		const previous = get.self<QueryAtomResult>();
		const { cacheKey, builtRequest } = normalizeQueryCacheIdentity(
			ctx,
			call,
		);
		const previousIdentity = lastIdentityByCtx.get(ctx);
		const currentIdentity: PreviousQueryIdentity | undefined =
			cacheKey !== undefined
				? { kind: "key", cacheKey }
				: stableInputAtom === undefined
					? { kind: "static-uncached" }
					: undefined;
		const sameIdentity =
			currentIdentity !== undefined &&
			previousIdentity !== undefined &&
			(currentIdentity.kind === "key"
				? previousIdentity.kind === "key" &&
					previousIdentity.cacheKey === currentIdentity.cacheKey
				: previousIdentity.kind === "static-uncached");
		if (currentIdentity !== undefined) {
			lastIdentityByCtx.set(ctx, currentIdentity);
		} else {
			lastIdentityByCtx.delete(ctx);
		}
		const retainPrevious = staleWhileRevalidate && sameIdentity;
		const cached =
			cacheKey === undefined
				? undefined
				: readFreshCachedExit({
						ctx,
						cacheKey,
						staleTimeMillis,
						minEpoch,
						cacheEpoch,
					});

		type RunState =
			| {
					readonly kind: "initializing";
					syncResult: QueryAtomResult | undefined;
			  }
			| { readonly kind: "active" }
			| { readonly kind: "stopped" };
		let runState: RunState =
			cached !== undefined
				? { kind: "active" }
				: { kind: "initializing", syncResult: undefined };
		const runOutcome = Deferred.makeUnsafe<RevalidationExit>();

		function resolveWaiters(outcome: RevalidationExit): void {
			Deferred.doneUnsafe(runOutcome, Effect.succeed(outcome));
		}

		if (cached !== undefined) {
			resolveWaiters(exitToRevalidationOutcome(cached));
		}

		function awaitThisRun(): Effect.Effect<RevalidationExit> {
			return Effect.suspend(() => {
				if (runState.kind === "stopped") {
					return Effect.succeed(
						Exit.succeed<RevalidationResult>({
							kind: "revalidated",
						}),
					);
				}
				return Deferred.await(runOutcome);
			});
		}

		latestWaiters.set(ctx, awaitThisRun);

		const handle: ActiveQueryHandle = {
			getPattern: () =>
				runState.kind === "stopped" ? undefined : call.pattern,
			refresh: () => {
				if (getCoreState(ctx).lifecycle === "disposed") {
					return Effect.succeed(
						Exit.succeed<RevalidationResult>({
							kind: "revalidated",
						}),
					);
				}
				// Reading the dirty atom synchronously triggers its refreshed run
				// immediately, even when the registry uses an async `scheduleTask`.
				ctx.registry.get(queryAtom);
				const nextWaiter = latestWaiters.get(ctx);
				return nextWaiter === undefined
					? Effect.succeed(
							Exit.succeed<RevalidationResult>({
								kind: "revalidated",
							}),
						)
					: nextWaiter();
			},
			stop: () => {
				runState = { kind: "stopped" };
				resolveWaiters(Exit.succeed({ kind: "revalidated" }));
			},
		};
		ctx.activeQueries.add(handle);

		if (cached !== undefined) {
			get.addFinalizer(() => {
				runState = { kind: "stopped" };
				ctx.activeQueries.delete(handle);
				if (latestWaiters.get(ctx) === awaitThisRun) {
					latestWaiters.delete(ctx);
				}
				resolveWaiters(Exit.succeed({ kind: "revalidated" }));
			});
			return AsyncResult.fromExit(cached) as QueryAtomResult;
		}

		const generation = ctx.generation;
		function onQueryExit(
			exit: Exit.Exit<QueryEndpointSuccess, QueryEndpointError>,
		): void {
			const typedExit = exit as Exit.Exit<
				QueryEndpointSuccess<Call>,
				QueryEndpointError<Call>
			>;
			if (cacheKey !== undefined) {
				writeCachedExit({
					ctx,
					cacheKey,
					pattern: call.pattern,
					exit: typedExit,
					generation,
					epoch: minEpoch,
					cacheEpoch,
					staleTimeMillis,
				});
			}
			resolveWaiters(exitToRevalidationOutcome(exit));
			if (runState.kind === "stopped") {
				return;
			}
			const nextResult = retainPrevious
				? AsyncResult.fromExitWithPrevious(
						typedExit,
						runState.kind === "initializing"
							? previous
							: get.self<QueryAtomResult>(),
					)
				: AsyncResult.fromExit(typedExit);
			if (runState.kind === "initializing") {
				runState.syncResult = nextResult;
			} else {
				get.setSelf(nextResult);
			}
		}

		const builtOption = builtRequest === undefined ? {} : { builtRequest };
		let detach: () => void;
		const shareKey =
			cacheKey === undefined
				? undefined
				: `${cacheKey}\0${generation}\0${minEpoch}\0${cacheEpoch}`;
		if (shareKey !== undefined) {
			let shared = ctx.sharedQueryFetches.get(shareKey);
			if (shared === undefined) {
				let sharedState: SharedFetchState = {
					kind: "starting",
					showWorkIndicator: call.skipWorkIndicator !== true,
				};
				function checkSharedSettled(): boolean {
					return sharedState.kind === "settled";
				}
				const listeners = new Set<
					(
						exit: Exit.Exit<
							QueryEndpointSuccess,
							QueryEndpointError
						>,
					) => void
				>([onQueryExit]);
				const effect = callApiEndpointEffect(ctx, call, {
					endsWithGeneration: true,
					...builtOption,
					onStart: (callId) => {
						if (sharedState.kind !== "starting") {
							return;
						}
						const showWorkIndicator = sharedState.showWorkIndicator;
						sharedState = {
							kind: "running",
							callId,
							showWorkIndicator,
						};
						if (showWorkIndicator && call.skipWorkIndicator) {
							setCallState(ctx, callId, {
								skipWorkIndicator: false,
							});
						}
					},
				});
				const record: SharedQueryFetch = {
					pattern: call.pattern,
					listeners,
					includeWork: () => {
						if (sharedState.kind === "starting") {
							sharedState = {
								kind: "starting",
								showWorkIndicator: true,
							};
						} else if (
							sharedState.kind === "running" &&
							!sharedState.showWorkIndicator
						) {
							sharedState = {
								...sharedState,
								showWorkIndicator: true,
							};
							setCallState(ctx, sharedState.callId, {
								skipWorkIndicator: false,
							});
						}
					},
					cancel: () => {
						cancelRun();
					},
				};
				const cancelRun = ctx.runtime.runCallback(effect, {
					onExit: (exit) => {
						sharedState = { kind: "settled" };
						if (ctx.sharedQueryFetches.get(shareKey) === record) {
							ctx.sharedQueryFetches.delete(shareKey);
						}
						const typedExit = exit as Exit.Exit<
							QueryEndpointSuccess,
							QueryEndpointError
						>;
						const snapshot = Array.from(listeners);
						listeners.clear();
						for (const listener of snapshot) {
							listener(typedExit);
						}
					},
				});
				shared = record;
				if (!checkSharedSettled()) {
					ctx.sharedQueryFetches.set(shareKey, record);
				}
			} else {
				if (call.skipWorkIndicator !== true) {
					shared.includeWork();
				}
				shared.listeners.add(onQueryExit);
			}
			const ownedShared = shared;
			detach = () => {
				ownedShared.listeners.delete(onQueryExit);
				if (ownedShared.listeners.size === 0) {
					if (ctx.sharedQueryFetches.get(shareKey) === ownedShared) {
						ctx.sharedQueryFetches.delete(shareKey);
					}
					ownedShared.cancel();
				}
			};
		} else {
			const effect = callApiEndpointEffect(ctx, call, {
				endsWithGeneration: true,
				...builtOption,
			});
			detach = ctx.runtime.runCallback(effect, {
				onExit: (exit) => {
					onQueryExit(
						exit as Exit.Exit<
							QueryEndpointSuccess,
							QueryEndpointError
						>,
					);
				},
			});
		}

		const syncResult =
			runState.kind === "initializing" ? runState.syncResult : undefined;
		if (runState.kind === "initializing") {
			runState = { kind: "active" };
		}

		get.addFinalizer(() => {
			runState = { kind: "stopped" };
			ctx.activeQueries.delete(handle);
			if (latestWaiters.get(ctx) === awaitThisRun) {
				latestWaiters.delete(ctx);
			}
			detach();
			resolveWaiters(Exit.succeed({ kind: "revalidated" }));
		});

		if (syncResult !== undefined) {
			return syncResult;
		}
		return retainPrevious
			? AsyncResult.waitingFrom(previous)
			: AsyncResult.initial(true);
	});

	return queryAtom;
}
