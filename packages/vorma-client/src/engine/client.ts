import type * as Clock from "effect/Clock";
import { callWithResult } from "primitives-ts/results";
import { rememberScroll } from "../dom/history.js";
import { readScrollPosition } from "../dom/scroll.js";
import type {
	NavTarget,
	RawApiEndpointCall,
	RawTarget,
} from "../protocol/generated-types.js";
import type {
	BootResult,
	ClientState,
	CoreOptions,
	InvalidateClientDataOptions,
	NavOptions,
	NavResult,
	PrefetchResult,
	RevalidationResult,
	VormaClient,
} from "../protocol/results.js";
import { closeBootMetadata } from "./boot-metadata.js";
import { bootClient } from "./boot.js";
import { createClientLoaderRegistry } from "./client-loaders.js";
import { releaseAllPendingOutputs } from "./commit.js";
import { INITIAL_CORE_STATE } from "./core-state.js";
import type { ClientCtx, RendererBinding } from "./ctx.js";
import { callApiEndpointRaw } from "./endpoints.js";
import { reportFailure, subscribeToEvents } from "./events.js";
import { INITIAL_FRESHNESS, retireDemand } from "./freshness.js";
import {
	advanceGeneration,
	closeActiveCandidate,
	restartPendingNav,
	startNav,
} from "./nav.js";
import {
	prefetchDestination,
	retirePreparationsAndOutputs,
} from "./prefetch.js";
import { closeRenderer } from "./renderer-ownership.js";
import { evictRetainedOutputs } from "./retained-outputs.js";
import {
	applyFreshness,
	cancelActiveRevalidation,
	cancelScheduledRevalidation,
	registerRevalidationDemand,
} from "./revalidation.js";
import {
	createClientDeferred,
	createClientRuntime,
	createClientScope,
} from "./runtime.js";
import { updateState } from "./state.js";
import { createSyncStore } from "./sync-store.js";
import {
	checkNavigableOrigin,
	readDestination,
	resolveClientTargetHref,
} from "./targets.js";
import { createUrlSyncOnCtx } from "./url-sync.js";
import { evictQueryCache, watchQuery } from "./watched-queries.js";
import { includeInWorkIndicatorOnCtx } from "./work-indicator.js";

/*
Creating a client starts nothing and touches no document. Each client instance
owns an Effect v4 runtime (`ClientRuntime`), synchronous boundary stores
(`SyncStore`), and per-instance caches with zero document singletons or
module-level mutable globals.
*/

export function createClientCtx(input: {
	readonly options: CoreOptions;
	readonly renderer: RendererBinding;
	readonly clock?: Clock.Clock;
}): ClientCtx {
	function reportListenerError(cause: unknown): void {
		reportFailure(ctx, "listener", cause);
	}
	function reportOutputCleanupError(cause: unknown): void {
		reportFailure(ctx, "client-output-cleanup", cause);
	}
	const scope = createClientScope({
		onCleanupErrorFn: (error) => {
			console.error("A Vorma cleanup failed.", error);
		},
	});
	const outputResourceScope = createClientScope({
		onCleanupErrorFn: reportOutputCleanupError,
	});
	const runtime = createClientRuntime(scope.effectScope, input.clock);

	const ctx: ClientCtx = {
		client: undefined,
		options: input.options,
		renderer: input.renderer,
		runtime,
		scope,
		outputResourceScope,
		retainedResources: new Map(),
		releaseFrameOutputs: () => undefined,
		pendingOutputReleases: [],
		state: createSyncStore({
			initialValue: INITIAL_CORE_STATE,
			compareValuesForEqualityFn: ({ left, right }) =>
				Object.is(left, right),
			onListenerErrorFn: reportListenerError,
		}),
		publicState: createSyncStore<ClientState | undefined>({
			initialValue: undefined,
			compareValuesForEqualityFn: ({ left, right }) =>
				Object.is(left, right),
			onListenerErrorFn: reportListenerError,
		}),
		eventListeners: new Set(),
		navStartListeners: new Set(),
		loaders: createClientLoaderRegistry((cause) => {
			reportFailure(ctx, "pattern-matching", cause);
		}),
		retainedOutputs: new Map(),
		prefetchEntries: new Map(),
		queryCache: new Map(),
		sharedQueryFetches: new Map(),
		applicationActivity: {
			activeCount: 0,
			listeners: new Set(),
		},
		pointerModality: "other",
		moduleMode: { kind: "production" },
		recordedRevalidationResults: new WeakSet(),
		bootMetadata: {
			kind: "unread",
			deferred: createClientDeferred<boolean>(),
		},
		lastSequence: 0,
		generation: 0,
		frameRevision: 0,
		scrollApplication: { kind: "unavailable" },
		navMachine: { kind: "idle" },
		activeRevalidation: undefined,
		freshness: INITIAL_FRESHNESS,
		rendererOwnership: { kind: "unmounted" },
		watchedQueries: new Set(),
		runsBySupersedeKey: new Map(),
		endpointRuns: new Set(),
		lastSkewKey: undefined,
	};
	return ctx;
}

/**
 * Resolves true when the client is ready, and false when its boot failed or it
 * was disposed.
 */
export function awaitBoot(ctx: ClientCtx): Promise<boolean> {
	const lifecycle = ctx.state.getValue().lifecycle;
	if (lifecycle !== "pre-boot" && lifecycle !== "booting") {
		return Promise.resolve(lifecycle === "ready");
	}
	return new Promise((resolve) => {
		const unsubscribe = ctx.state.subscribe(({ value }) => {
			if (
				value.lifecycle === "pre-boot" ||
				value.lifecycle === "booting"
			) {
				return;
			}
			unsubscribe();
			queueMicrotask(() => {
				resolve(ctx.state.getValue().lifecycle === "ready");
			});
		});
	});
}

/** Creates an instance-first `VormaClient` bound directly to `ctx`. */
export function createClientFromCtx(ctx: ClientCtx): VormaClient {
	/** Stops everything that the client owns. A failed boot keeps its failure screen mounted. */
	function closeClient(options: { readonly unmount: boolean }): void {
		const frame = ctx.state.getValue().frame;
		if (frame?.entryKey !== undefined) {
			rememberScroll(frame.entryKey, readScrollPosition());
		}
		closeActiveCandidate(ctx);
		cancelActiveRevalidation(ctx);
		cancelScheduledRevalidation(ctx);
		for (const query of Array.from(ctx.watchedQueries)) {
			query.stopWatching();
		}
		applyFreshness(
			ctx,
			retireDemand(ctx.freshness, { kind: "client-disposed" }),
		);
		retirePreparationsAndOutputs(ctx);
		ctx.queryCache.clear();
		ctx.sharedQueryFetches.clear();
		ctx.applicationActivity.listeners.clear();
		for (const run of Array.from(ctx.endpointRuns)) {
			run.interrupt("disposed");
		}
		closeBootMetadata(ctx);
		ctx.scope.dispose();
		ctx.runtime.close();
		function finishOutputs(): void {
			releaseAllPendingOutputs(ctx);
			ctx.releaseFrameOutputs();
			ctx.outputResourceScope.dispose();
			ctx.retainedResources.clear();
		}
		if (options.unmount) {
			closeRenderer(ctx, finishOutputs);
		} else {
			finishOutputs();
		}
	}

	async function navigate(
		target: NavTarget & NavOptions,
	): Promise<NavResult> {
		const runtime = target as RawTarget & NavOptions;
		const href = resolveClientTargetHref(ctx, runtime);
		if (href.kind === "error") {
			return { kind: "invalid-target", msg: href.error };
		}
		const lifecycle = ctx.state.getValue().lifecycle;
		if (
			(lifecycle === "pre-boot" || lifecycle === "booting") &&
			!(await awaitBoot(ctx))
		) {
			return { kind: "client-disposed" };
		}
		return startNav(ctx, {
			href: href.value,
			replace: runtime.replace === true,
			historyState: runtime.historyState,
			scrollToTop: runtime.scrollToTop,
			scrollToHash: runtime.scrollToHash,
			skipWorkIndicator: runtime.skipWorkIndicator === true,
			forceServerPreparation: runtime.forceServerPreparation === true,
			source: "navigate",
			read: "shared",
		});
	}

	async function prefetch(
		target: NavTarget & { readonly signal?: AbortSignal },
	): Promise<PrefetchResult> {
		const runtime = target as RawTarget & {
			readonly signal?: AbortSignal;
		};
		const href = resolveClientTargetHref(ctx, runtime);
		if (href.kind === "error") {
			return { kind: "invalid-target", msg: href.error };
		}
		const url = callWithResult(
			() => new URL(href.value, window.location.href),
		);
		if (url.kind === "error" || !checkNavigableOrigin(url.value)) {
			return {
				kind: "invalid-target",
				msg: "A prefetch needs a page on this origin.",
			};
		}
		const lifecycle = ctx.state.getValue().lifecycle;
		if (
			(lifecycle === "pre-boot" || lifecycle === "booting") &&
			!(await awaitBoot(ctx))
		) {
			return { kind: "client-disposed" };
		}
		if (ctx.state.getValue().lifecycle !== "ready") {
			return { kind: "client-disposed" };
		}
		return prefetchDestination(ctx, {
			url: url.value,
			signal: runtime.signal,
		});
	}

	function toHref(target: NavTarget) {
		const href = resolveClientTargetHref(ctx, target as RawTarget);
		return href.kind === "ok"
			? ({ kind: "href", href: href.value } as const)
			: ({ kind: "invalid-target", msg: href.error } as const);
	}

	async function revalidate(options?: {
		readonly skipWorkIndicator?: boolean;
	}): Promise<RevalidationResult> {
		const lifecycle = ctx.state.getValue().lifecycle;
		if (
			(lifecycle === "pre-boot" || lifecycle === "booting") &&
			!(await awaitBoot(ctx))
		) {
			return { kind: "client-disposed" };
		}
		if (ctx.state.getValue().lifecycle !== "ready") {
			return { kind: "client-disposed" };
		}
		return new Promise((resolve) => {
			registerRevalidationDemand(ctx, {
				immediate: false,
				skipWorkIndicator: options?.skipWorkIndicator === true,
				waiter: resolve,
			});
		});
	}

	async function invalidateClientData(
		options?: InvalidateClientDataOptions,
	): Promise<RevalidationResult> {
		const lifecycle = ctx.state.getValue().lifecycle;
		if (
			(lifecycle === "pre-boot" || lifecycle === "booting") &&
			!(await awaitBoot(ctx))
		) {
			return { kind: "client-disposed" };
		}
		if (ctx.state.getValue().lifecycle !== "ready") {
			return { kind: "client-disposed" };
		}
		const isScoped =
			options !== undefined &&
			(options.destinations !== undefined ||
				options.patterns !== undefined ||
				options.endpoints !== undefined);
		if (isScoped) {
			if (
				options.destinations !== undefined ||
				options.patterns !== undefined
			) {
				evictRetainedOutputs(ctx, {
					...(options.destinations === undefined
						? {}
						: { destinations: options.destinations }),
					...(options.patterns === undefined
						? {}
						: { patterns: options.patterns }),
				});
			}
			if (options.endpoints !== undefined) {
				evictQueryCache(ctx, options.endpoints);
			}
			if (options.skipRevalidate === true) {
				return { kind: "revalidated" };
			}
			const currentFrame = ctx.state.getValue().frame;
			const currentDestination =
				currentFrame === undefined
					? undefined
					: readDestination(new URL(currentFrame.href));
			const matchesCurrentPage =
				currentFrame !== undefined &&
				((options.destinations !== undefined &&
					currentDestination !== undefined &&
					options.destinations.includes(currentDestination)) ||
					(options.patterns !== undefined &&
						currentFrame.entries.some((entry) =>
							options.patterns!.includes(entry.pattern),
						)));
			if (matchesCurrentPage) {
				return new Promise((resolve) => {
					registerRevalidationDemand(ctx, {
						immediate: true,
						skipWorkIndicator: false,
						waiter: resolve,
						preserveRetainedOutputs: true,
					});
				});
			}
			if (options.endpoints !== undefined) {
				const endpointSet = new Set(options.endpoints);
				for (const query of ctx.watchedQueries) {
					const pattern = query.getPattern();
					if (pattern !== undefined && endpointSet.has(pattern)) {
						query.fetchForDemand();
					}
				}
			}
			return { kind: "revalidated" };
		}
		return new Promise((resolve) => {
			advanceGeneration(ctx);
			if (options?.skipRevalidate === true) {
				resolve({ kind: "revalidated" });
				return;
			}
			registerRevalidationDemand(ctx, {
				immediate: true,
				skipWorkIndicator: false,
				waiter: resolve,
			});
			restartPendingNav(ctx);
		});
	}

	const client: VormaClient = {
		boot: async (): Promise<BootResult> => {
			if (ctx.state.getValue().lifecycle !== "pre-boot") {
				return {
					kind: "failure",
					msg: "A client boots once, and never after it is disposed.",
					cause: new Error(
						"The client already started or was disposed.",
					),
				};
			}
			updateState(ctx, (state) => {
				return {
					...state,
					lifecycle: "booting",
					frame: undefined,
				};
			});
			return bootClient(ctx, {
				teardownFn: closeClient,
			});
		},
		dispose: () => {
			const lifecycle = ctx.state.getValue().lifecycle;
			if (lifecycle === "disposed") {
				return;
			}
			ctx.state.setValue({
				...ctx.state.getValue(),
				lifecycle: "disposed",
			});
			closeClient({ unmount: true });
		},
		getState: () => ctx.publicState.getValue(),
		subscribe: (listener) => {
			return ctx.publicState.subscribe(
				({ value: state, previousValue: previousState }) => {
					if (state !== undefined) {
						listener({ state, previousState });
					}
				},
			);
		},
		subscribeEvents: (listener) => subscribeToEvents(ctx, listener),
		navigate,
		prefetch,
		toHref,
		callApiEndpoint: async (call) => {
			return (await callApiEndpointRaw(ctx, call as RawApiEndpointCall, {
				endsWithGeneration: true,
			})) as never;
		},
		watchQuery: (call, options) => watchQuery(ctx, call, options),
		revalidate,
		invalidateClientData,
		createUrlSync: (options) => createUrlSyncOnCtx(ctx, options),
		includeInWorkIndicator: (promise) =>
			includeInWorkIndicatorOnCtx(ctx, promise),
	};
	ctx.client = client;
	return client;
}

/**
 * Creates a Vorma client backed by a low-level `RendererBinding`. The core
 * never inspects a renderer; the adapter supplies `RendererBinding`.
 */
export function createClientCore(input: {
	readonly options: CoreOptions;
	readonly renderer: RendererBinding;
	readonly clock?: Clock.Clock;
}): VormaClient {
	return createClientFromCtx(createClientCtx(input));
}
