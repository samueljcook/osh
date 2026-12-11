import * as Cause from "effect/Cause";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as PubSub from "effect/PubSub";
import type * as AtomRegistry from "effect/reactivity/AtomRegistry";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";
import { createActivityTracker } from "primitives-ts/async-work/activity-indicator";
import { getErrorMsg } from "primitives-ts/error-msgs";
import type {
	NavTarget,
	RawApiEndpointCall,
	RawTarget,
} from "../protocol/generated-types.ts";
import { clientStateAtom, coreStateAtom } from "./atoms.ts";
import { awaitBoot, closeBootMetadata, settleBoot } from "./boot-metadata.ts";
import { bootClient } from "./boot.ts";
import { createClientCache } from "./client-cache.ts";
import { createClientLoaderRegistry } from "./client-loaders.ts";
import { releaseAllUnreleasedOutputs } from "./commit.ts";
import { INITIAL_CORE_STATE } from "./core-state.ts";
import type { ClientCtx, RendererBinding, RevalidationExit } from "./ctx.ts";
import { callApiEndpointEffect } from "./endpoints.ts";
import type { RevalidationError } from "./errors.ts";
import { ClientBootError, NavError, PrefetchError } from "./errors.ts";
import { registerNavFailureReporter, reportFailure } from "./events.ts";
import { INITIAL_FRESHNESS, retireDemand } from "./freshness.ts";
import type { NavigationHost } from "./host.ts";
import { createImmediatePackRegistry } from "./immediate-packs.ts";
import { cancelActiveImmediateReconciliation } from "./immediate-reconciliation.ts";
import { closeActiveCandidate, restartPendingNav, startNav } from "./nav.ts";
import { evictQueryCache } from "./queries.ts";
import { closeRendererEffect } from "./renderer-ownership.ts";
import {
	applyFreshness,
	awaitFreshReads,
	cancelActiveRevalidation,
	cancelScheduledRevalidation,
	refreshActiveQueries,
	registerRevalidationDemand,
} from "./revalidation.ts";
import {
	checkSelectedPage,
	createRouteCacheStore,
	evictRouteCacheSelection,
	prefetchDestinationEffect,
	retireAllRouteCache,
} from "./route-cache.ts";
import {
	awaitExitDeferred,
	closeScope,
	createClientRuntime,
	unwrapExitEffect,
} from "./runtime.ts";
import { getCoreState, updateState, writeCoreState } from "./state.ts";
import {
	checkNavigableOrigin,
	resolveTargetHref,
	toTargetHref,
} from "./targets.ts";
import type {
	ClientEvent,
	CoreOptions,
	InvalidateClientDataOptions,
	NavOptions,
	NavResult,
	PrefetchResult,
	RevalidationResult,
	VormaClientService,
} from "./types.ts";
import { syncUrlOnCtx } from "./url-sync.ts";
import { trackWorkOnCtx } from "./work-indicator.ts";

/*
Creating a client context starts nothing and touches no host APIs. Each client
instance owns an Effect v4 runtime (`ClientRuntime`), a scoped `AtomRegistry`,
an unbounded `PubSub` for client events, and per-instance caches with zero
document singletons or module-level mutable globals.
*/

export function createClientCtx(input: {
	readonly host: NavigationHost<any>;
	readonly registry: AtomRegistry.AtomRegistry;
	readonly services?: Context.Context<never>;
	readonly getServices?: () => Context.Context<never>;
	readonly options: CoreOptions<any, any, any>;
	readonly renderer: RendererBinding;
	readonly clock?: Clock.Clock;
}): ClientCtx {
	const readInherited =
		input.getServices ?? (() => input.services ?? Context.empty());
	function readServices(): Context.Context<never> {
		const inherited = readInherited();
		return input.clock === undefined
			? inherited
			: Context.add(inherited, Clock.Clock, input.clock);
	}
	const scope = Scope.makeUnsafe("sequential");
	const outputResourceScope = Scope.makeUnsafe("sequential");
	const runtime = createClientRuntime(scope, readServices);
	const eventsPubSub = Effect.runSync(PubSub.unbounded<ClientEvent>());

	input.registry.set(coreStateAtom, INITIAL_CORE_STATE);

	const ctx: ClientCtx = {
		startRedirectNav: (redirectInput) => {
			return startNav(ctx, {
				href: redirectInput.href,
				replace: true,
				historyState: undefined,
				scrollToTop: undefined,
				scrollToHash: undefined,
				skipWorkIndicator: redirectInput.skipWorkIndicator,
				source: "redirect",
				read: redirectInput.read,
			});
		},
		host: input.host,
		options: input.options,
		renderer: input.renderer,
		runtime,
		scope,
		outputResourceScope,
		retainedResources: new Map(),
		releaseFrameOutputs: () => undefined,
		acknowledgedRevision: 0,
		frameCommitWaiters: new Map(),
		unreleasedDepartingOutputs: new Set(),
		registry: input.registry,
		coreState: INITIAL_CORE_STATE,
		eventsPubSub,
		navStartListeners: new Set(),
		loaders: createClientLoaderRegistry((cause) => {
			reportFailure(ctx, "pattern-matching", cause);
		}),
		routeCache: createRouteCacheStore(scope),
		immediatePacks: createImmediatePackRegistry(),
		activeImmediateReconciliation: undefined,
		queryCache: createClientCache({ owner: scope }),
		endpointCacheEpochs: new Map(),
		sharedQueryFetches: new Map(),
		applicationActivity: createActivityTracker({
			onListenerErrorFn: (cause) => reportFailure(ctx, "listener", cause),
		}),
		revalidationDebounce: runtime.createTimerHandle(),
		pointerModality: "other",
		recordedRevalidationExits: new WeakSet(),
		bootMetadata: {
			kind: "unread",
			deferred: Deferred.makeUnsafe<boolean>(),
		},
		bootSettled: Deferred.makeUnsafe<boolean>(),
		lastSequence: 0,
		generation: 0,
		frameRevision: 0,
		scrollApplication: { kind: "unavailable" },
		navMachine: { kind: "idle" },
		activeRevalidation: undefined,
		freshness: INITIAL_FRESHNESS,
		rendererOwnership: { kind: "unmounted" },
		activeQueries: new Set(),
		runsBySupersedeKey: new Map(),
		endpointRuns: new Set(),
		lastSkewKey: undefined,
	};
	return ctx;
}

/**
 * Advances the generation: late results of older reads are discarded, reusable
 * page and query caches are retired, and any running revalidation is cancelled
 * so that the caller's demand starts a fresh read.
 */
function advanceGeneration(ctx: ClientCtx): void {
	ctx.generation += 1;
	ctx.queryCache.clear();
	ctx.sharedQueryFetches.clear();
	ctx.loaders.clearConfirmedPaths();
	cancelActiveImmediateReconciliation(ctx);
	ctx.immediatePacks.clear();
	retireAllRouteCache(ctx);
	for (const run of Array.from(ctx.endpointRuns)) {
		if (run.endsWithGeneration) {
			run.interrupt("generation-retired");
		}
	}
	cancelActiveRevalidation(ctx, { abandonRunningAttempt: true });
}

export type ManagedClient = {
	readonly client: VormaClientService;
	readonly boot: () => Effect.Effect<void, ClientBootError>;
	readonly dispose: () => void;
	readonly disposeEffect: () => Effect.Effect<void>;
};

/** Creates a `VormaClientService` and its lifecycle controls bound directly to `ctx`. */
export function createManagedClientFromCtx(ctx: ClientCtx): ManagedClient {
	function reportOutputCleanupError(cause: unknown): void {
		reportFailure(ctx, "client-output-cleanup", cause);
	}

	function finishOutputsEffect(): Effect.Effect<void> {
		return Effect.suspend(() => {
			releaseAllUnreleasedOutputs(ctx);
			ctx.releaseFrameOutputs();
			return Scope.close(ctx.outputResourceScope, Exit.void).pipe(
				Effect.catchCause((cause) => {
					if (!Cause.hasInterruptsOnly(cause)) {
						reportOutputCleanupError(Cause.squash(cause));
					}
					return Effect.void;
				}),
				Effect.ensuring(
					Effect.sync(() => {
						ctx.retainedResources.clear();
					}),
				),
			);
		});
	}

	/** Stops everything that the client owns. A failed boot keeps its failure screen mounted. */
	function closeClientEffect(options: {
		readonly unmount: boolean;
	}): Effect.Effect<void> {
		return Effect.suspend(() => {
			const frame = getCoreState(ctx).frame;
			if (frame?.entryKey !== undefined) {
				ctx.host.rememberScroll(
					frame.entryKey,
					ctx.host.readScrollPosition(),
				);
			}
			closeActiveCandidate(ctx);
			ctx.host.clearPendingHostState();
			cancelActiveImmediateReconciliation(ctx);
			ctx.immediatePacks.clear();
			cancelActiveRevalidation(ctx);
			cancelScheduledRevalidation(ctx);
			for (const query of Array.from(ctx.activeQueries)) {
				query.stop();
			}
			applyFreshness(ctx, retireDemand(ctx.freshness, Exit.interrupt()));
			retireAllRouteCache(ctx);
			ctx.queryCache.clear();
			ctx.sharedQueryFetches.clear();
			for (const run of Array.from(ctx.endpointRuns)) {
				run.interrupt("disposed");
			}
			closeBootMetadata(ctx);
			settleBoot(ctx, false);
			Effect.runFork(PubSub.shutdown(ctx.eventsPubSub));
			closeScope(ctx.scope);
			if (options.unmount) {
				return closeRendererEffect(ctx, finishOutputsEffect);
			}
			return finishOutputsEffect();
		});
	}

	function navigate(
		target: NavTarget & NavOptions,
	): Effect.Effect<NavResult, NavError> {
		return Effect.suspend(() => {
			const runtimeTarget = target as RawTarget & NavOptions;
			const href = resolveTargetHref(
				runtimeTarget,
				ctx.host.getCurrentHref(),
			);
			if (Result.isFailure(href)) {
				return Effect.fail(
					new NavError({
						stage: "target",
						msg: href.failure,
						cause: new Error(href.failure),
					}),
				);
			}
			return Effect.gen(function* () {
				const lifecycle = getCoreState(ctx).lifecycle;
				if (lifecycle === "pre-boot" || lifecycle === "booting") {
					const booted = yield* awaitBoot(ctx);
					if (!booted) {
						return yield* Effect.interrupt;
					}
				}
				return yield* startNav(ctx, {
					href: href.success,
					replace: runtimeTarget.replace === true,
					historyState: runtimeTarget.historyState,
					scrollToTop: runtimeTarget.scrollToTop,
					scrollToHash: runtimeTarget.scrollToHash,
					skipWorkIndicator: runtimeTarget.skipWorkIndicator === true,
					forceServerPreparation:
						runtimeTarget.forceServerPreparation === true,
					source: "navigate",
					read: "shared",
				});
			});
		});
	}

	function prefetch(
		target: NavTarget,
	): Effect.Effect<PrefetchResult, PrefetchError> {
		return Effect.suspend(() => {
			const runtimeTarget = target as RawTarget;
			const baseHref = ctx.host.getCurrentHref();
			const href = resolveTargetHref(runtimeTarget, baseHref);
			if (Result.isFailure(href)) {
				return Effect.fail(
					new PrefetchError({
						reason: "invalid-target",
						msg: href.failure,
						cause: new Error(href.failure),
					}),
				);
			}
			const url = Result.try(() => new URL(href.success, baseHref));
			if (
				Result.isFailure(url) ||
				!checkNavigableOrigin(url.success, baseHref)
			) {
				const msg = "A prefetch needs a page on this origin.";
				return Effect.fail(
					new PrefetchError({
						reason: "invalid-target",
						msg,
						cause: Result.isFailure(url)
							? url.failure
							: new Error(msg),
					}),
				);
			}
			return Effect.gen(function* () {
				const lifecycle = getCoreState(ctx).lifecycle;
				if (lifecycle === "pre-boot" || lifecycle === "booting") {
					const booted = yield* awaitBoot(ctx);
					if (!booted) {
						return yield* Effect.interrupt;
					}
				}
				if (getCoreState(ctx).lifecycle !== "ready") {
					return yield* Effect.interrupt;
				}
				return yield* prefetchDestinationEffect(ctx, {
					url: url.success,
				});
			});
		});
	}

	function requestRevalidation(
		input: Omit<Parameters<typeof registerRevalidationDemand>[1], "waiter">,
	): Effect.Effect<RevalidationResult, RevalidationError> {
		return Effect.suspend(() => {
			const completion = Deferred.makeUnsafe<RevalidationExit>();
			registerRevalidationDemand(ctx, {
				...input,
				waiter: (exit) => {
					Deferred.doneUnsafe(completion, Effect.succeed(exit));
				},
			});
			return awaitExitDeferred(completion);
		});
	}

	function revalidate(options?: {
		readonly skipWorkIndicator?: boolean;
	}): Effect.Effect<RevalidationResult, RevalidationError> {
		return Effect.gen(function* () {
			const lifecycle = getCoreState(ctx).lifecycle;
			if (lifecycle === "pre-boot" || lifecycle === "booting") {
				const booted = yield* awaitBoot(ctx);
				if (!booted) {
					return yield* Effect.interrupt;
				}
			}
			if (getCoreState(ctx).lifecycle !== "ready") {
				return yield* Effect.interrupt;
			}
			return yield* requestRevalidation({
				immediate: false,
				skipWorkIndicator: options?.skipWorkIndicator === true,
			});
		});
	}

	function invalidateClientData(
		options?: InvalidateClientDataOptions,
	): Effect.Effect<RevalidationResult, RevalidationError> {
		return Effect.gen(function* () {
			const lifecycle = getCoreState(ctx).lifecycle;
			if (lifecycle === "pre-boot" || lifecycle === "booting") {
				const booted = yield* awaitBoot(ctx);
				if (!booted) {
					return yield* Effect.interrupt;
				}
			}
			if (getCoreState(ctx).lifecycle !== "ready") {
				return yield* Effect.interrupt;
			}
			const scoped =
				options !== undefined &&
				(options.destinations !== undefined ||
					options.patterns !== undefined ||
					options.endpoints !== undefined);
			if (scoped) {
				const selection = {
					destinations: new Set(options.destinations),
					patterns: new Set(options.patterns),
				};
				if (
					selection.destinations.size > 0 ||
					selection.patterns.size > 0
				) {
					evictRouteCacheSelection(ctx, selection);
				}
				if (options.endpoints !== undefined) {
					evictQueryCache(ctx, options.endpoints);
				}
				if (options.skipRevalidate === true) {
					return { kind: "revalidated" as const };
				}
				const currentFrame = getCoreState(ctx).frame;
				const endpoints = new Set(options.endpoints);
				if (
					currentFrame !== undefined &&
					checkSelectedPage(selection, currentFrame)
				) {
					return yield* requestRevalidation({
						immediate: true,
						skipWorkIndicator: false,
						endpoints,
					});
				}
				return yield* unwrapExitEffect(
					awaitFreshReads(refreshActiveQueries(ctx, endpoints)),
				);
			}
			advanceGeneration(ctx);
			if (options?.skipRevalidate === true) {
				return { kind: "revalidated" as const };
			}
			const completion = Deferred.makeUnsafe<RevalidationExit>();
			registerRevalidationDemand(ctx, {
				immediate: true,
				skipWorkIndicator: false,
				waiter: (exit) => {
					Deferred.doneUnsafe(completion, Effect.succeed(exit));
				},
			});
			restartPendingNav(ctx);
			return yield* awaitExitDeferred(completion);
		});
	}

	function go(delta: number): Effect.Effect<void, NavError> {
		return Effect.suspend(() => {
			if (!Number.isInteger(delta)) {
				const msg = `History traversal delta must be a finite integer (received ${String(delta)}).`;
				return Effect.fail(
					new NavError({
						stage: "target",
						msg,
						cause: new RangeError(msg),
					}),
				);
			}
			return Effect.gen(function* () {
				const lifecycle = getCoreState(ctx).lifecycle;
				if (lifecycle === "pre-boot" || lifecycle === "booting") {
					const booted = yield* awaitBoot(ctx);
					if (!booted) {
						return yield* Effect.interrupt;
					}
				}
				const current = getCoreState(ctx);
				if (
					current.lifecycle !== "ready" ||
					current.frame === undefined ||
					ctx.navMachine.kind === "disposed"
				) {
					return yield* Effect.interrupt;
				}
				if (delta === 0) {
					return;
				}
				const moved = ctx.host.moveHistory(delta);
				if (Result.isFailure(moved)) {
					const msg =
						getErrorMsg(moved.failure) ??
						"The host history traversal failed.";
					return yield* Effect.fail(
						new NavError({
							stage: "commit",
							msg,
							cause: moved.failure,
						}),
					);
				}
			});
		});
	}

	function back(): Effect.Effect<void, NavError> {
		return go(-1);
	}

	function forward(): Effect.Effect<void, NavError> {
		return go(1);
	}

	const client: VormaClientService = {
		registry: ctx.registry,
		navigate,
		go,
		back,
		forward,
		prefetch,
		toHref: toTargetHref,
		callApiEndpoint: (call) => {
			return callApiEndpointEffect(ctx, call as RawApiEndpointCall, {
				endsWithGeneration: true,
			}) as never;
		},
		revalidate,
		invalidateClientData,
		trackWork: (effect) => trackWorkOnCtx(ctx, effect),
		events: Stream.fromPubSub(ctx.eventsPubSub),
		syncUrl: (options) => syncUrlOnCtx(ctx, options),
		getState: Effect.sync(() => ctx.registry.get(clientStateAtom)),
	};
	registerNavFailureReporter(client, (error) => {
		reportFailure(ctx, "nav", error);
	});

	function boot(): Effect.Effect<void, ClientBootError> {
		return Effect.suspend(() => {
			if (getCoreState(ctx).lifecycle !== "pre-boot") {
				return Effect.fail(
					new ClientBootError({
						msg: "A client boots once, and never after it is disposed.",
						cause: new Error(
							"The client already started or was disposed.",
						),
					}),
				);
			}
			updateState(ctx, (state) => {
				return {
					...state,
					lifecycle: "booting",
					frame: undefined,
				};
			});
			return ctx.runtime.provideServices(
				bootClient(ctx, { teardownFn: closeClientEffect }),
			);
		});
	}

	let disposeStarted: Effect.Effect<void> | undefined;

	function disposeEffect(): Effect.Effect<void> {
		return Effect.suspend(() => {
			const coreState = getCoreState(ctx);
			if (coreState.lifecycle === "disposed") {
				return disposeStarted ?? Effect.void;
			}
			writeCoreState(ctx, { ...coreState, lifecycle: "disposed" });
			const closing = closeClientEffect({ unmount: true });
			disposeStarted = closing;
			return closing;
		});
	}

	function dispose(): void {
		Effect.runCallback(disposeEffect());
	}

	return { client, boot, dispose, disposeEffect };
}
