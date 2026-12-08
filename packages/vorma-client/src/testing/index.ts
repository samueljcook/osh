/**
 * `@vorma/client/testing` provides renderer-neutral in-memory test helpers
 * backed by a real scoped `AtomRegistry` and `VormaClientService`.
 * Applications importing this entry must declare `effect` 4.2 or later.
 */

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import type * as Exit from "effect/Exit";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as PubSub from "effect/PubSub";
import * as AtomRegistry from "effect/reactivity/AtomRegistry";
import * as Result from "effect/Result";
import * as Stream from "effect/Stream";
import {
	projectAdapterFrame,
	type LinkIntent,
	type VormaAdapterHost,
} from "../adapter/index.ts";
import {
	applicationContextsAtom,
	committedFrameAtom,
	clientStateAtom,
	coreStateAtom,
} from "../engine/atoms.ts";
import { VormaClient } from "../engine/coordinator.ts";
import type {
	CommittedFrame,
	CoreState,
	RouteEntry,
} from "../engine/core-state.ts";
import {
	EndpointTransportError,
	InvalidTargetError,
	NavError,
	PrefetchError,
	type ApiEndpointError,
} from "../engine/errors.ts";
import { registerNavFailureReporter } from "../engine/events.ts";
import {
	DEFAULT_BASE_HREF,
	readDestination,
	resolveTargetHref,
} from "../engine/targets.ts";
import type {
	ActiveApiEndpointCall,
	ApiEndpointCallId,
	ApiEndpointSuccess,
	BuildSkew,
	ClientEvent,
	CommitReason,
	InvalidateClientDataOptions,
	NavOptions,
	NavResult,
	PageError,
	PendingNav,
	PrefetchResult,
	RevalidationResult,
	RevalidationState,
	SyncUrlOptions,
	VormaClientService,
} from "../engine/types.ts";
import type {
	AnyApiEndpointCall,
	AnyPatternMatch,
	NavTarget,
	RawTarget,
} from "../protocol/generated-types.ts";
import type { DocumentAttrs, HeadItem } from "../protocol/wire.ts";

/** Seeded route pattern match for a test page state. */
export type VormaTestPageMatch = {
	/** Authored route pattern string (for example, `"/"` or `"/rooms/:room_id"`). */
	readonly pattern: string;
	/** Decoded named route parameters; defaults to `{}`. */
	readonly params?: Readonly<Record<string, string>>;
	/** Decoded splat path segments; defaults to `[]`. */
	readonly splatValues?: ReadonlyArray<string>;
	/** Decoded search input for this view position. */
	readonly input?: unknown;
	/** Server loader output for this view position. */
	readonly serverOutput?: unknown;
	/** Client loader output for this view position. */
	readonly clientOutput?: unknown;
};

/** Initial or updated client state values seeded into a test client's `AtomRegistry`. */
export type VormaTestStateSeed = {
	/** Absolute URL or origin-relative path of the committed page; defaults to `"/"`. */
	readonly href?: string;
	/** Base origin used to resolve relative `href` values; defaults to `"http://localhost"`. */
	readonly origin?: string;
	/** Cross-browser history entry key recorded on the committed page entry. */
	readonly historyEntryKey?: string | undefined;
	/** History state attached to the committed page entry. */
	readonly historyState?: unknown;
	/** Ordered matched route positions from root layout to leaf view; defaults to `[]`. */
	readonly matches?: ReadonlyArray<VormaTestPageMatch>;
	/** Active page error on the committed frame, if any. */
	readonly error?: PageError;
	/** Commit reason recorded on the page state; defaults to `"boot"`. */
	readonly commitReason?: CommitReason;
	/** Active pending navigation state, if any. */
	readonly nav?: PendingNav;
	/** Most recent settled navigation exit, if any. */
	readonly lastNavResult?: Exit.Exit<NavResult, NavError>;
	/** Current revalidation slice; defaults to idle with no last result. */
	readonly revalidation?: RevalidationState;
	/** In-flight prefetch destinations; defaults to `[]`. */
	readonly prefetches?: ReadonlyArray<{ readonly href: string }>;
	/** Active in-flight API endpoint calls; defaults to `[]`. */
	readonly apiEndpointCalls?: ReadonlyArray<ActiveApiEndpointCall>;
	/** Whether the global work indicator is visible; defaults to `false`. */
	readonly workIndicatorVisible?: boolean;
	/** Active build skew state, if any. */
	readonly buildSkew?: BuildSkew;
};

/** Optional operation overrides supplied to `createVormaTestClient`. */
export type VormaTestClientHandlers = {
	/** Overrides `client.navigate`; defaults to updating the seeded page `href` and `historyState`. */
	readonly navigateFn?: VormaClientService["navigate"];
	/** Overrides `client.go`; defaults to succeeding after validating and recording the delta. */
	readonly goFn?: VormaClientService["go"];
	/** Overrides `client.prefetch`; defaults to succeeding with `{ kind: "ready" }`. */
	readonly prefetchFn?: VormaClientService["prefetch"];
	/** Overrides `client.callApiEndpoint`; defaults to failing with `EndpointTransportError`. */
	readonly callApiEndpointFn?: (
		call: AnyApiEndpointCall,
	) => Effect.Effect<ApiEndpointSuccess, ApiEndpointError>;
	/** Overrides `client.revalidate`; defaults to succeeding with `{ kind: "revalidated" }`. */
	readonly revalidateFn?: VormaClientService["revalidate"];
	/** Overrides `client.invalidateClientData`; defaults to succeeding with `{ kind: "revalidated" }`. */
	readonly invalidateClientDataFn?: VormaClientService["invalidateClientData"];
};

/** Options accepted by `createVormaTestClient`. */
export type VormaTestClientOptions = {
	/** Initial client state seeded into the test `AtomRegistry`. */
	readonly state?: VormaTestStateSeed;
	/** Optional operation overrides for the test `VormaClientService`. */
	readonly handlers?: VormaTestClientHandlers;
	/** Optional existing `AtomRegistry` to populate; creates a fresh isolated registry when omitted. */
	readonly registry?: AtomRegistry.AtomRegistry;
	/** Optional extra Effect services merged into the test client's assembled service context. */
	readonly services?: Context.Context<never>;
};

/** Recorded `client.navigate` invocation. */
export type VormaTestNavCall = {
	/** Raw navigation target and options passed to `client.navigate`. */
	readonly target: NavTarget & NavOptions;
	/** Encoded href resolved from `target`. */
	readonly href: string;
};

/** Recorded `client.prefetch` invocation. */
export type VormaTestPrefetchCall = {
	/** Raw navigation target passed to `client.prefetch`. */
	readonly target: NavTarget;
	/** Encoded href resolved from `target`. */
	readonly href: string;
};

/** Recorded renderer failure reported to the test adapter host. */
export type VormaTestRenderFailure = {
	/** Frame revision that failed to render. */
	readonly revision: number;
	/** Zero-based route position index that failed to render. */
	readonly positionIndex: number;
	/** Matched route pattern at `positionIndex`, if any. */
	readonly pattern: string | undefined;
	/** Underlying thrown render error. */
	readonly cause: unknown;
};

/** Recorded calls and failures observed by a `VormaTestClient`. */
export type VormaTestCalls = {
	/** Recorded `client.navigate` invocations with their resolved hrefs. */
	readonly navigations: ReadonlyArray<VormaTestNavCall>;
	/** Recorded `client.go`, `client.back`, and `client.forward` deltas. */
	readonly historyTraversals: ReadonlyArray<number>;
	/** Recorded `client.prefetch` invocations with their resolved hrefs. */
	readonly prefetches: ReadonlyArray<VormaTestPrefetchCall>;
	/** Recorded `client.callApiEndpoint` calls. */
	readonly apiEndpointCalls: ReadonlyArray<AnyApiEndpointCall>;
	/** Recorded `client.revalidate` option payloads. */
	readonly revalidations: ReadonlyArray<
		{ readonly skipWorkIndicator?: boolean } | undefined
	>;
	/** Recorded `client.invalidateClientData` option payloads. */
	readonly invalidations: ReadonlyArray<
		InvalidateClientDataOptions | undefined
	>;
	/** Recorded unhandled navigation failures reported through the client's `"nav"` failure channel. */
	readonly navFailures: ReadonlyArray<NavError>;
	/** Recorded link target or interaction failures reported to the adapter host. */
	readonly linkFailures: ReadonlyArray<unknown>;
	/** Recorded renderer failures reported to the adapter host. */
	readonly renderFailures: ReadonlyArray<VormaTestRenderFailure>;
};

/** Controllable in-memory Vorma test client backed by a real scoped `AtomRegistry`. */
export type VormaTestClient = {
	/** Test `VormaClientService` instance wired to `registry` and recording all calls. */
	readonly client: VormaClientService;
	/** Isolated `AtomRegistry` seeded with `coreStateAtom` and `applicationContextsAtom`. */
	readonly registry: AtomRegistry.AtomRegistry;
	/** Adapter host wired to `client` and `registry` for React, Effect UI, and custom adapters. */
	readonly host: VormaAdapterHost;
	/** Effect `Layer` providing `VormaClient` and `AtomRegistry` from this test client. */
	readonly layer: Layer.Layer<VormaClient | AtomRegistry.AtomRegistry>;
	/** Live arrays of calls and failures recorded by this test client. */
	readonly calls: VormaTestCalls;
	/** Replaces the seeded test state in `registry` and advances the frame revision. */
	readonly setState: (state: VormaTestStateSeed) => void;
	/** Updates the current seeded test state in `registry` and advances the frame revision. */
	readonly updateState: (
		updateFn: (current: VormaTestStateSeed) => VormaTestStateSeed,
	) => void;
	/** Emits a `ClientEvent` on `client.events` for testing event subscribers. */
	readonly emitEvent: (event: ClientEvent) => void;
	/** Clears all recorded entries in `calls`. */
	readonly clearCalls: () => void;
	/** Disposes `registry` (when created internally) and shuts down the test event PubSub. */
	readonly dispose: () => void;
};

const EMPTY_HEAD: ReadonlyArray<HeadItem> = [];

const EMPTY_DOCUMENT_ATTRS: DocumentAttrs = {
	html: {},
	head: {},
	body: {},
};

const IDLE_REVALIDATION: RevalidationState = {
	phase: "idle",
	lastResult: Option.none(),
};

function resolveTestOrigin(seed: VormaTestStateSeed): string {
	if (seed.origin !== undefined) {
		return new URL(seed.origin).origin;
	}
	if (seed.href !== undefined && URL.canParse(seed.href)) {
		return new URL(seed.href).origin;
	}
	return new URL(DEFAULT_BASE_HREF).origin;
}

function buildRouteEntries(
	matches: ReadonlyArray<VormaTestPageMatch>,
): ReadonlyArray<RouteEntry> {
	return matches.map((entry) => {
		const params = entry.params ?? {};
		const splatValues = entry.splatValues ?? [];
		const match = {
			pattern: entry.pattern,
			params,
			splatValues,
			input: entry.input,
			serverOutput: entry.serverOutput,
			clientOutput: entry.clientOutput,
		} as AnyPatternMatch;
		return {
			pattern: entry.pattern,
			params,
			splatValues,
			input: entry.input,
			view: undefined,
			serverOutput: entry.serverOutput,
			clientOutput: entry.clientOutput,
			match,
		};
	});
}

function buildCoreState(input: {
	readonly seed: VormaTestStateSeed;
	readonly revision: number;
}): CoreState {
	const { seed, revision } = input;
	const origin = resolveTestOrigin(seed);
	const resolvedUrl = new URL(seed.href ?? "/", origin);
	const entries = buildRouteEntries(seed.matches ?? []);
	const frame: CommittedFrame = {
		kind: "prepared",
		revision,
		href: resolvedUrl.href,
		destination: readDestination(resolvedUrl),
		historyState: seed.historyState,
		entries,
		error:
			seed.error === undefined
				? undefined
				: {
						positionIndex: 0,
						pattern: entries[0]?.pattern,
						error: seed.error,
					},
		head: EMPTY_HEAD,
		documentAttrs: EMPTY_DOCUMENT_ATTRS,
		stylesheets: [],
		readSequence: revision,
		generation: 0,
		preparedAt: 0,
		records: [],
		serverFailure: undefined,
		entryKey: seed.historyEntryKey,
		entryPosition: undefined,
		entryNavigationIndex: undefined,
		commitReason: seed.commitReason ?? "boot",
		clientOnlySearchShapes: [],
		scrollIntent: undefined,
	};
	return {
		lifecycle:
			seed.error?.kind === "boot-failure" ? "boot-failed" : "ready",
		frame,
		nav: seed.nav,
		lastNavResult: seed.lastNavResult,
		revalidation: seed.revalidation ?? IDLE_REVALIDATION,
		prefetches: seed.prefetches ?? [],
		apiEndpointCalls: seed.apiEndpointCalls ?? [],
		workIndicatorVisible: seed.workIndicatorVisible ?? false,
		buildSkew: seed.buildSkew,
	};
}

/**
 * Creates a controllable, in-memory Vorma test client backed by a real scoped
 * `AtomRegistry`, real target href encoding, and a `VormaAdapterHost`.
 */
export function createVormaTestClient(
	options?: VormaTestClientOptions,
): VormaTestClient {
	const ownsRegistry = options?.registry === undefined;
	const registry = options?.registry ?? AtomRegistry.make();
	const handlers = options?.handlers ?? {};
	const eventsPubSub = PubSub.unbounded<ClientEvent>().pipe(Effect.runSync);

	let currentSeed: VormaTestStateSeed = { ...options?.state };
	let revision = 1;
	let callSequence = 0;

	const navigations: Array<VormaTestNavCall> = [];
	const historyTraversals: Array<number> = [];
	const prefetches: Array<VormaTestPrefetchCall> = [];
	const apiEndpointCalls: Array<AnyApiEndpointCall> = [];
	const revalidations: Array<
		{ readonly skipWorkIndicator?: boolean } | undefined
	> = [];
	const invalidations: Array<InvalidateClientDataOptions | undefined> = [];
	const navFailures: Array<NavError> = [];
	const linkFailures: Array<unknown> = [];
	const renderFailures: Array<VormaTestRenderFailure> = [];

	const calls: VormaTestCalls = {
		navigations,
		historyTraversals,
		prefetches,
		apiEndpointCalls,
		revalidations,
		invalidations,
		navFailures,
		linkFailures,
		renderFailures,
	};

	function writeSeed(next: VormaTestStateSeed): void {
		currentSeed = { ...next };
		revision += 1;
		registry.set(
			coreStateAtom,
			buildCoreState({ seed: currentSeed, revision }),
		);
	}

	registry.set(
		coreStateAtom,
		buildCoreState({ seed: currentSeed, revision }),
	);

	function toHref(
		target: NavTarget,
	): Result.Result<string, InvalidTargetError> {
		const resolved = resolveTargetHref(target as RawTarget);
		return Result.isSuccess(resolved)
			? Result.succeed(resolved.success)
			: Result.fail(new InvalidTargetError({ msg: resolved.failure }));
	}

	function navigate(
		target: NavTarget & NavOptions,
	): Effect.Effect<NavResult, NavError> {
		return Effect.suspend(() => {
			const resolved = resolveTargetHref(target as RawTarget);
			if (Result.isFailure(resolved)) {
				return Effect.fail(
					new NavError({
						stage: "target",
						msg: resolved.failure,
						cause: new Error(resolved.failure),
					}),
				);
			}
			const href = resolved.success;
			navigations.push({ target, href });
			if (handlers.navigateFn !== undefined) {
				return handlers.navigateFn(target);
			}
			const origin = resolveTestOrigin(currentSeed);
			const nextUrl = new URL(href, origin);
			writeSeed({
				...currentSeed,
				href: nextUrl.href,
				historyState: target.historyState,
				commitReason: "nav",
			});
			return Effect.succeed({ kind: "committed", href: nextUrl.href });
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
			historyTraversals.push(delta);
			if (handlers.goFn !== undefined) {
				return handlers.goFn(delta);
			}
			return Effect.void;
		});
	}

	function back(): Effect.Effect<void, NavError> {
		return go(-1);
	}

	function forward(): Effect.Effect<void, NavError> {
		return go(1);
	}

	function prefetch(
		target: NavTarget,
	): Effect.Effect<PrefetchResult, PrefetchError> {
		return Effect.suspend(() => {
			const resolved = resolveTargetHref(target as RawTarget);
			if (Result.isFailure(resolved)) {
				return Effect.fail(
					new PrefetchError({
						reason: "invalid-target",
						msg: resolved.failure,
						cause: new Error(resolved.failure),
					}),
				);
			}
			const href = resolved.success;
			prefetches.push({ target, href });
			if (handlers.prefetchFn !== undefined) {
				return handlers.prefetchFn(target);
			}
			return Effect.succeed({ kind: "ready" as const });
		});
	}

	function revalidate(revalidateOptions?: {
		readonly skipWorkIndicator?: boolean;
	}): Effect.Effect<RevalidationResult, never> {
		return Effect.suspend(() => {
			revalidations.push(revalidateOptions);
			if (handlers.revalidateFn !== undefined) {
				return handlers.revalidateFn(
					revalidateOptions,
				) as Effect.Effect<RevalidationResult, never>;
			}
			return Effect.succeed({ kind: "revalidated" as const });
		});
	}

	function invalidateClientData(
		invalidationOptions?: InvalidateClientDataOptions,
	): Effect.Effect<RevalidationResult, never> {
		return Effect.suspend(() => {
			invalidations.push(invalidationOptions);
			if (handlers.invalidateClientDataFn !== undefined) {
				return handlers.invalidateClientDataFn(
					invalidationOptions,
				) as Effect.Effect<RevalidationResult, never>;
			}
			return Effect.succeed({ kind: "revalidated" as const });
		});
	}

	function syncUrl<E, R>(
		syncOptions: SyncUrlOptions<E, R>,
	): Effect.Effect<void, E | NavError, R> {
		return Stream.runForEach(syncOptions.targets, (target) => {
			return Effect.asVoid(
				navigate({
					...target,
					replace: syncOptions.replace ?? true,
					scrollToTop: syncOptions.scrollToTop ?? false,
					scrollToHash: syncOptions.scrollToHash ?? false,
					skipWorkIndicator: syncOptions.skipWorkIndicator === true,
				}),
			);
		});
	}

	const client: VormaClientService = {
		registry,
		navigate,
		go,
		back,
		forward,
		prefetch,
		toHref,
		callApiEndpoint: (call) => {
			return Effect.suspend(() => {
				const rawCall = call as AnyApiEndpointCall;
				apiEndpointCalls.push(rawCall);
				if (handlers.callApiEndpointFn !== undefined) {
					return handlers.callApiEndpointFn(rawCall);
				}
				callSequence += 1;
				const msg = `No test handler configured for ${rawCall.method} ${rawCall.pattern}.`;
				return Effect.fail(
					new EndpointTransportError({
						callId: `test-call-${String(callSequence)}` as ApiEndpointCallId,
						msg,
						cause: new Error(msg),
					}),
				);
			}) as never;
		},
		revalidate: revalidate as VormaClientService["revalidate"],
		invalidateClientData:
			invalidateClientData as VormaClientService["invalidateClientData"],
		trackWork: (effect) => effect,
		events: Stream.fromPubSub(eventsPubSub),
		syncUrl,
		getState: Effect.sync(() => registry.get(clientStateAtom)),
	};
	registerNavFailureReporter(client, (error) => {
		navFailures.push(error);
		PubSub.publishUnsafe(eventsPubSub, {
			kind: "failure-reported",
			source: "nav",
			cause: error,
		});
	});

	const baseServices = options?.services ?? Context.empty();
	const assembledServices = Context.add(
		Context.add(baseServices, VormaClient, client),
		AtomRegistry.AtomRegistry,
		registry,
	);
	registry.set(applicationContextsAtom, Option.some(assembledServices));

	function createTestLinkIntent(input: {
		readonly getHref: () => string | undefined;
	}): LinkIntent {
		let timer: ReturnType<typeof setTimeout> | undefined;
		function clearPendingTimer(): void {
			if (timer !== undefined) {
				clearTimeout(timer);
				timer = undefined;
			}
		}
		function triggerPrefetch(): void {
			const href = input.getHref();
			if (href !== undefined) {
				Effect.runFork(Effect.ignore(prefetch({ href })));
			}
		}
		return {
			start: (_source, delayMillis) => {
				clearPendingTimer();
				if (delayMillis === undefined || delayMillis <= 0) {
					triggerPrefetch();
					return;
				}
				timer = setTimeout(() => {
					timer = undefined;
					triggerPrefetch();
				}, delayMillis);
			},
			end: () => {
				clearPendingTimer();
			},
			cancelPointer: () => {
				clearPendingTimer();
			},
			reset: () => {
				clearPendingTimer();
			},
		};
	}

	const host: VormaAdapterHost = {
		client,
		registry,
		getServices: () => assembledServices,
		getFrame: () => projectAdapterFrame(registry.get(committedFrameAtom)),
		subscribeToFrame: (listener) => {
			return registry.subscribe(committedFrameAtom, (frame) => {
				listener(projectAdapterFrame(frame));
			});
		},
		markFrameCommitted: () => {},
		reportRenderFailure: (failure) => {
			renderFailures.push(failure);
			PubSub.publishUnsafe(eventsPubSub, {
				kind: "failure-reported",
				source: "render",
				cause: failure.cause,
			});
		},
		reportLinkFailure: (cause) => {
			linkFailures.push(cause);
			PubSub.publishUnsafe(eventsPubSub, {
				kind: "failure-reported",
				source: "link",
				cause,
			});
		},
		createLinkIntent: createTestLinkIntent,
	};

	const layer: Layer.Layer<VormaClient | AtomRegistry.AtomRegistry> =
		Layer.succeedContext(
			Context.add(
				Context.add(Context.empty(), VormaClient, client),
				AtomRegistry.AtomRegistry,
				registry,
			),
		);

	return {
		client,
		registry,
		host,
		layer,
		calls,
		setState: writeSeed,
		updateState: (updateFn) => {
			writeSeed(updateFn(currentSeed));
		},
		emitEvent: (event) => {
			Effect.runSync(PubSub.publish(eventsPubSub, event));
		},
		clearCalls: () => {
			navigations.length = 0;
			historyTraversals.length = 0;
			prefetches.length = 0;
			apiEndpointCalls.length = 0;
			revalidations.length = 0;
			invalidations.length = 0;
			navFailures.length = 0;
			linkFailures.length = 0;
			renderFailures.length = 0;
		},
		dispose: () => {
			Effect.runFork(PubSub.shutdown(eventsPubSub));
			if (ownsRegistry) {
				registry.dispose();
			}
		},
	};
}
