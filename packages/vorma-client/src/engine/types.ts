import type * as Clock from "effect/Clock";
import type * as Effect from "effect/Effect";
import type * as Exit from "effect/Exit";
import type * as Layer from "effect/Layer";
import type * as Option from "effect/Option";
import type * as AtomRegistry from "effect/reactivity/AtomRegistry";
import type * as Result from "effect/Result";
import type * as Schedule from "effect/Schedule";
import type * as Scope from "effect/Scope";
import type * as Stream from "effect/Stream";
import type { RedirectStatus } from "../protocol/contract.ts";
import type {
	AnyApiEndpointCall,
	AnyPatternMatch,
	ApiEndpointOutputOf,
	MutationApiEndpointCall,
	NavTarget,
	PageTarget,
	RejectUndeclaredOptions,
} from "../protocol/generated-types.ts";
import type { VormaClient } from "./coordinator.ts";
import type {
	ApiEndpointError,
	ClientBootError,
	InvalidTargetError,
	NavError,
	PrefetchError,
	RevalidationError,
} from "./errors.ts";
import type { BeforeLeaveFn, CancelPageCommit } from "./views.ts";

/*
Public Effect-first result, state, event, service, and option types for
`@vorma/client`.
*/

declare const API_ENDPOINT_CALL_ID: unique symbol;

/** An opaque identity that Vorma assigns to one endpoint call. */
export type ApiEndpointCallId = string & {
	readonly [API_ENDPOINT_CALL_ID]: true;
};

// Pages and errors

/**
 * A page's failure at its first failing position. A server failure carries a
 * declared error, a rejection with its client message, or neither. A browser
 * failure carries the status and client message that the thrown value gave
 * (an object with a numeric `status` and a string `clientMsg`), or 500 and
 * "An unexpected error occurred.", and the thrown value as `cause`.
 */
export type PageError<DeclaredError = unknown> =
	/** A server loader returned one of its declared domain errors. */
	| {
			readonly kind: "declared-error";
			/** Typed declared error payload returned by the failing server loader. */
			readonly declaredError: DeclaredError;
			/** HTTP status code associated with the declared error. */
			readonly status: number;
	  }
	/** Server middleware or a loader rejected the request with a public client message. */
	| {
			readonly kind: "rejection";
			/** Public rejection message sent by the server. */
			readonly clientMsg: string;
			/** HTTP status code associated with the rejection. */
			readonly status: number;
	  }
	/** A server loader failed without disclosing a declared error payload. */
	| {
			readonly kind: "undeclared-failure";
			/** HTTP status code returned for the failure. */
			readonly status: number;
	  }
	/** A view's `clientLoader` failed during page preparation. */
	| {
			readonly kind: "client-loader-failure";
			/** Route pattern of the view position where the client loader failed. */
			readonly pattern: string;
			/** HTTP-style status code derived from the thrown failure or defaulting to 500. */
			readonly status: number;
			/** Public error message derived from the thrown failure or a generic fallback. */
			readonly clientMsg: string;
			/** Underlying failure value raised by the client loader. */
			readonly cause: unknown;
	  }
	/** A view component threw while rendering in the browser. */
	| {
			readonly kind: "render-failure";
			/** Route pattern of the failing view position, or `undefined` for an unattributed root render error. */
			readonly pattern: string | undefined;
			/** HTTP-style status code derived from the thrown failure or defaulting to 500. */
			readonly status: number;
			/** Public error message derived from the thrown failure or a generic fallback. */
			readonly clientMsg: string;
			/** Underlying value thrown during rendering. */
			readonly cause: unknown;
	  }
	/** Initial client boot failed before the initial page could mount. */
	| {
			readonly kind: "boot-failure";
			/** HTTP-style status code associated with the boot failure. */
			readonly status: number;
			/** Public error message describing the boot failure. */
			readonly clientMsg: string;
			/** Underlying cause of the boot failure. */
			readonly cause: unknown;
	  };

/** Event that caused the committed page state to be produced. */
export type CommitReason = "boot" | "nav" | "popstate" | "revalidation";

/** The committed page. */
export type PageState = {
	/** Canonical URL of the committed page. */
	readonly href: string;
	/** Stable cross-browser key identifying this history entry, or `undefined` when unavailable. */
	readonly historyEntryKey: string | undefined;
	/** History state of the committed entry, or `undefined` when the entry has none. */
	readonly historyState: unknown;
	/** Ordered list of matched view positions from root layout to leaf view. */
	readonly matches: ReadonlyArray<AnyPatternMatch>;
	/** Active page error if the page failed at a view position, or `undefined` on success. */
	readonly error: PageError | undefined;
	/** Reason this page state was committed. */
	readonly commitReason: CommitReason;
};

/** A page's identity without its data, as client loaders receive it. */
export type PatternMatchSummary = {
	/** Route pattern of the matched view position. */
	readonly pattern: string;
	/** Decoded named path parameters for this position. */
	readonly params: Readonly<Record<string, string>>;
	/** Decoded splat path segments for this position. */
	readonly splatValues: ReadonlyArray<string>;
	/** Decoded route and search input for this position. */
	readonly input: unknown;
};

// Navigation, prefetch, and revalidation success outcomes

/** Trigger that initiated a client navigation. */
export type NavSource = "navigate" | "popstate" | "redirect";

/** Successful outcome of a client navigation attempt. */
export type NavResult =
	/** The destination page committed and replaced the active page. */
	| {
			readonly kind: "committed";
			/** Canonical URL of the committed destination page. */
			readonly href: string;
	  }
	/** The destination matched the active page without requiring a commit. */
	| {
			readonly kind: "unchanged";
			/** Canonical URL of the unchanged page. */
			readonly href: string;
	  }
	/** A newer navigation replaced this navigation before it committed. */
	| { readonly kind: "superseded" }
	/** A transition hook or `commitPageFn` cancelled the commit. */
	| { readonly kind: "cancelled" }
	/** Another origin, a refused build, or a response that is not Vorma's triggered a full document navigation. */
	| {
			readonly kind: "document-nav";
			/** Target URL handed off to browser document navigation. */
			readonly href: string;
	  };

/** Successful outcome of a route prefetch attempt. */
export type PrefetchResult =
	/** The route data and modules are prepared and ready in the prefetch cache. */
	| { readonly kind: "ready" }
	/** The target is already the committed page or the page being navigated to. */
	| { readonly kind: "not-needed" }
	/** Interruption, revalidation, or invalidation retired this prefetch. */
	| { readonly kind: "superseded" }
	/** An active navigation adopted this in-flight prefetch. */
	| { readonly kind: "taken-by-nav" };

/** Category describing why a page or query revalidation failed. */
export type RevalidationFailureReason = "page" | "query" | "build-skew";

/** Successful outcome of a page or query revalidation attempt. */
export type RevalidationResult =
	/** Revalidation completed and refreshed active data. */
	| { readonly kind: "revalidated" }
	/** A transition hook or `commitPageFn` cancelled committing the refreshed page. */
	| { readonly kind: "cancelled" };

// Endpoint call success outcomes

type ApiEndpointSuccessCommon = {
	/** Opaque identifier assigned to this API endpoint call. */
	readonly callId: ApiEndpointCallId;
	/** HTTP status code returned by the server. */
	readonly status: number;
	/** HTTP response headers returned by the server. */
	readonly headers: Headers;
};

/** Successful result of a query API endpoint call. */
export type QueryEndpointSuccess<
	Call extends AnyApiEndpointCall = AnyApiEndpointCall,
> = ApiEndpointSuccessCommon & {
	readonly kind: "success";
	/** Decoded output payload returned by the query endpoint. */
	readonly output: ApiEndpointOutputOf<Call>;
};

/** Successful result of a mutation API endpoint call. */
export type MutationEndpointSuccess<
	Call extends AnyApiEndpointCall = AnyApiEndpointCall,
> =
	/** The mutation completed and returned an output payload. */
	| (ApiEndpointSuccessCommon & {
			readonly kind: "success";
			/** Decoded output payload returned by the mutation endpoint. */
			readonly output: ApiEndpointOutputOf<Call>;
			/** Present when the mutation scheduled post-dispatch revalidation. */
			readonly revalidation: Option.Option<
				Effect.Effect<RevalidationResult, RevalidationError>
			>;
	  })
	/** The mutation completed with a redirect directive to another page. */
	| {
			readonly kind: "redirect";
			/** Opaque identifier assigned to this mutation call. */
			readonly callId: ApiEndpointCallId;
			/** Destination URL returned by the redirect response. */
			readonly href: string;
			/** HTTP redirect status code returned by the server, when present. */
			readonly redirectStatus: RedirectStatus | undefined;
			/** Effect that executes the client navigation to `href`. */
			readonly nav: Effect.Effect<NavResult, NavError>;
			/** Present when the mutation scheduled post-dispatch revalidation. */
			readonly revalidation: Option.Option<
				Effect.Effect<RevalidationResult, RevalidationError>
			>;
	  };

/** Successful result type for an API endpoint call, narrowed by query versus mutation. */
export type ApiEndpointSuccess<
	Call extends AnyApiEndpointCall = AnyApiEndpointCall,
> = Call extends MutationApiEndpointCall
	? MutationEndpointSuccess<Call>
	: QueryEndpointSuccess<Call>;

// Reactive state snapshots

/** Details recorded when the server refuses a request because the client build is stale. */
export type BuildSkew = {
	/** Build identifier embedded in this running browser client. */
	readonly clientBuildId: string;
	/** The build that the server named; undefined when the refusing response did not name one. */
	readonly serverBuildId: string | undefined;
	/** URL of the request that encountered build skew. */
	readonly requestedHref: string;
	/** Kind of Vorma request that encountered build skew. */
	readonly requestKind: RequestKind;
	/** HTTP status code of the refusing response. */
	readonly status: number;
};

/** Kind of HTTP request that Vorma issues to the server. */
export type RequestKind =
	| "nav"
	| "prefetch"
	| "revalidation"
	| "query"
	| "mutation";

/** Snapshot of an in-flight navigation. */
export type PendingNav = {
	/** Destination URL of the pending navigation. */
	readonly href: string;
	/** Trigger that initiated the pending navigation. */
	readonly source: NavSource;
	/** True when this navigation is excluded from triggering the work indicator. */
	readonly skipWorkIndicator: boolean;
};

/** Reactive navigation state snapshot. */
export type NavState = {
	/** Pending navigation, or `Option.none()` when idle. */
	readonly pending: Option.Option<PendingNav>;
	/** Exit of the most recently completed navigation, or `Option.none()` before any navigation settles. */
	readonly lastResult: Option.Option<Exit.Exit<NavResult, NavError>>;
};

/** Reactive revalidation lifecycle state snapshot. */
export type RevalidationState = {
	/** Exit of the most recently settled revalidation, or `Option.none()` before any revalidation finishes. */
	readonly lastResult: Option.Option<
		Exit.Exit<RevalidationResult, RevalidationError>
	>;
} & (
	| {
			/** No revalidation is scheduled, running, or waiting for retry. */
			readonly phase: "idle";
	  }
	/** A debounced revalidation is queued to run shortly. */
	| {
			readonly phase: "scheduled";
			/** True when the scheduled revalidation is excluded from the work indicator. */
			readonly skipWorkIndicator: boolean;
	  }
	/** A revalidation request is actively running. */
	| {
			readonly phase: "running";
			/** True when the running revalidation is excluded from the work indicator. */
			readonly skipWorkIndicator: boolean;
	  }
	/** A suspended demand awaits another trigger after failure or cancellation. */
	| {
			readonly phase: "suspended";
			/** True when the suspended revalidation is excluded from the work indicator. */
			readonly skipWorkIndicator: boolean;
	  }
);

/** Snapshot of an in-flight API endpoint call. */
export type ActiveApiEndpointCall = {
	/** Opaque identifier assigned to this active call. */
	readonly callId: ApiEndpointCallId;
	/** Whether this call targets a query or mutation endpoint. */
	readonly kind: "query" | "mutation";
	/** HTTP method of the endpoint call. */
	readonly method: string;
	/** Route pattern of the target endpoint. */
	readonly pattern: string;
	/** Request URL once the request is built, or `undefined` while preparing. */
	readonly href: string | undefined;
	/** Lifecycle phase of the call (`preparing` before dispatch, `sent` while awaiting a response). */
	readonly phase: "preparing" | "sent";
	/** True when this call is excluded from triggering the work indicator. */
	readonly skipWorkIndicator: boolean;
};

/** Reactive snapshot of background client work and the global work indicator. */
export type WorkState = {
	/** Active route prefetches identified by destination URL. */
	readonly prefetches: ReadonlyArray<{ readonly href: string }>;
	/** Active query and mutation endpoint calls. */
	readonly apiEndpointCalls: ReadonlyArray<ActiveApiEndpointCall>;
	/** True while the debounced global work indicator should be visible. */
	readonly workIndicatorVisible: boolean;
};

/** Point-in-time aggregate snapshot of all Vorma client state. */
export type ClientState = {
	/** Committed page state. */
	readonly page: PageState;
	/** Pending navigation, or `undefined` when no navigation is in flight. */
	readonly nav: PendingNav | undefined;
	/** Exit of the most recently settled navigation, or `undefined` before any navigation finishes. */
	readonly lastNavResult: Exit.Exit<NavResult, NavError> | undefined;
	/** Active revalidation lifecycle state. */
	readonly revalidation: RevalidationState;
	/** Active route prefetches identified by destination URL. */
	readonly prefetches: ReadonlyArray<{ readonly href: string }>;
	/** Active query and mutation endpoint calls. */
	readonly apiEndpointCalls: ReadonlyArray<ActiveApiEndpointCall>;
	/** Visibility state of the global work indicator. */
	readonly workIndicator: { readonly visible: boolean };
	/** Recorded build skew details if a request was refused for skew, or `undefined` otherwise. */
	readonly buildSkew: BuildSkew | undefined;
};

/** Subsystem that reported an unhandled or observational client failure. */
export type FailureSource =
	| "boot"
	| "nav"
	| "revalidation"
	| "client-loader"
	| "client-output-cleanup"
	| "pattern-matching"
	| "render"
	| "link"
	| "listener";

/** Event emitted on `VormaClientService.events`. */
export type ClientEvent =
	/** An API endpoint call finished with either a success value or a typed error. */
	| {
			readonly kind: "api-endpoint-call-settled";
			/** Opaque identifier of the settled API endpoint call. */
			readonly callId: ApiEndpointCallId;
			/** Final Effect `Exit` of the settled API endpoint call. */
			readonly exit: Exit.Exit<ApiEndpointSuccess, ApiEndpointError>;
	  }
	/** A client subsystem reported a failure for observability. */
	| {
			readonly kind: "failure-reported";
			/** Subsystem that reported the failure. */
			readonly source: FailureSource;
			/** Underlying failure cause reported by the subsystem. */
			readonly cause: unknown;
	  };

// Options

/** Context passed to `PrepareRequestFn` before Vorma dispatches a request. */
export type PrepareRequestCtx = {
	/** Outgoing `Request` constructed by Vorma. */
	readonly request: Request;
	/** Kind of Vorma request being prepared. */
	readonly requestKind: RequestKind;
	/** Endpoint call identifier for query or mutation requests, or `undefined` for page requests. */
	readonly callId: ApiEndpointCallId | undefined;
};

/**
 * Prepares each request that Vorma sends, for example to add a header. The
 * returned request replaces the one that Vorma built.
 */
export type PrepareRequestFn<R = never> = (
	ctx: PrepareRequestCtx,
) => Effect.Effect<Request, unknown, R>;

/** Context passed to `CommitPageFn` when committing a prepared page transition. */
export type CommitPageCtx = {
	/** Cause of the pending page commit. */
	readonly reason: Exclude<CommitReason, "boot">;
	/** Page state committed before this transition. */
	readonly current: PageState;
	/** Prepared page state that will commit when `commit()` is called. */
	readonly next: PageState;
	/** Writes history, applies the document, and swaps the page, synchronously. */
	readonly commit: () => void;
};

/**
 * Decides how each page commit happens. It must call `commit` or return
 * `CancelPageCommit` before it succeeds; otherwise the commit fails.
 */
export type CommitPageFn<R = never> = (
	ctx: CommitPageCtx,
) => Effect.Effect<void | CancelPageCommit, unknown, R>;

/** Timing and filtering configuration for the global work indicator. */
export type WorkIndicatorOptions = {
	/** Delay before showing the indicator; must be finite and between 0 and 2,147,483,647 milliseconds. Defaults to 12. */
	readonly startDelayMillis?: number;
	/** Delay after work finishes before hiding the indicator; must be finite and between 0 and 2,147,483,647 milliseconds. Defaults to 12. */
	readonly stopDelayMillis?: number;
	/** Minimum duration the indicator stays visible once shown; must be finite and between 0 and 2,147,483,647 milliseconds. Defaults to 0. */
	readonly minVisibleMillis?: number;
	/** Excludes navigations from activating the work indicator when true. */
	readonly skipNavs?: boolean;
	/** Excludes revalidations from activating the work indicator when true. */
	readonly skipRevalidations?: boolean;
	/** Excludes API endpoint calls from activating the work indicator when true. */
	readonly skipApiEndpointCalls?: boolean;
};

/** Configuration for automatic page revalidation when the browser window regains focus. */
export type RevalidateOnWindowFocusOptions = {
	/**
	 * A window focus revalidates a page that was prepared at least this long
	 * ago. Must be finite and zero or more; boot fails otherwise.
	 */
	readonly focusRevalidateStaleMillis: number;
	/** Excludes window-focus revalidations from activating the work indicator when true. */
	readonly skipWorkIndicator?: boolean;
};

/** Options of a navigation. */
export type NavOptions = {
	/** Replaces the history entry instead of adding one. */
	readonly replace?: boolean;
	/** A URL hash still scrolls to its target when false. */
	readonly scrollToTop?: boolean;
	/** False disables hash scrolling independently of scrolling to the top. */
	readonly scrollToHash?: boolean;
	/** Must be structured-cloneable. */
	readonly historyState?: unknown;
	/** Excludes this navigation from activating the work indicator when true. */
	readonly skipWorkIndicator?: boolean;
	/** Forces a server round trip even when only explicitly declared client-only query parameters changed. */
	readonly forceServerPreparation?: boolean;
};

/**
 * Options of `invalidateClientData`. Without `destinations`, `patterns`, or
 * `endpoints`, invalidation covers the entire client; with any of them, it
 * covers only the selected caches and active queries.
 */
export type InvalidateClientDataOptions = {
	/** Specific destination hrefs for which cached page entries are invalidated. */
	readonly destinations?: ReadonlyArray<string>;
	/** Route patterns for which cached page entries are invalidated. */
	readonly patterns?: ReadonlyArray<string>;
	/** Endpoint patterns for which cached query entries and active queries are invalidated. */
	readonly endpoints?: ReadonlyArray<string>;
	/** Clears matching caches without triggering immediate revalidation when true. */
	readonly skipRevalidate?: boolean;
};

/** Options of `createQueryAtom`. */
export type QueryAtomOptions = {
	/**
	 * Reuses a settled query answer for this many milliseconds before
	 * refetching. Must be finite and 0 or greater, or `Infinity` to cache
	 * until explicit invalidation, revalidation, generation change, disposal,
	 * or cache eviction. Defaults to 0.
	 */
	readonly staleTimeMillis?: number;
	/** Keeps showing the previous answer with `waiting: true` while refreshing. Defaults to true. */
	readonly staleWhileRevalidate?: boolean;
};

/** Options of `syncUrl`. */
export type SyncUrlOptions<E = never, R = never> = {
	/** Stream of page targets to synchronize into the browser URL. */
	readonly targets: Stream.Stream<PageTarget, E, R>;
	/** Delay before synchronizing URL updates; must be finite and between 0 and 2,147,483,647 milliseconds. Defaults to 0. */
	readonly debounceMillis?: number;
	/** Defaults to true. */
	readonly replace?: boolean;
	/** Defaults to false. */
	readonly scrollToTop?: boolean;
	/** Defaults to false. */
	readonly scrollToHash?: boolean;
	/** Excludes URL-sync navigations from activating the work indicator when true. */
	readonly skipWorkIndicator?: boolean;
};

/** Options accepted by every adapter's `createVormaClient`. */
export type CoreOptions<Services = never, ServicesError = never> = {
	/**
	 * Application-level Effect services provided to loaders, hooks, commands, and
	 * `clientRuntime`. The layer may require `VormaClient` and `AtomRegistry` at
	 * construction time.
	 */
	readonly services?: Layer.Layer<
		Services,
		ServicesError,
		VormaClient | AtomRegistry.AtomRegistry
	>;
	/** Optional background program forked into the client's `Scope` after boot commits. */
	readonly browserProgram?: Effect.Effect<
		unknown,
		unknown,
		VormaClient | AtomRegistry.AtomRegistry | NoInfer<Services>
	>;
	/** Optional hook that transforms each outgoing request before Vorma sends it. */
	readonly prepareRequestFn?: PrepareRequestFn<
		VormaClient | NoInfer<Services>
	>;
	/**
	 * Application-level pre-flight guard invoked before server preparation starts
	 * for a navigation or history traversal.
	 */
	readonly beforeLeaveFn?: BeforeLeaveFn<VormaClient | NoInfer<Services>>;
	/** Optional hook that wraps or customizes how each page commit executes. */
	readonly commitPageFn?: CommitPageFn<VormaClient | NoInfer<Services>>;
	/**
	 * Timing and filtering overrides for the global work indicator. When
	 * omitted, the work indicator runs with its default timings (12-millisecond
	 * start delay, 12-millisecond stop delay, and 0-millisecond minimum visible
	 * duration) and includes navigations, revalidations, API endpoint calls,
	 * and `trackWork`.
	 */
	readonly workIndicator?: WorkIndicatorOptions;
	/** Optional configuration for revalidating stale pages when the browser window regains focus. */
	readonly revalidateOnWindowFocus?: RevalidateOnWindowFocusOptions;
	/** Optional retry schedule applied to failed automatic revalidation attempts. */
	readonly revalidationRetrySchedule?: Schedule.Schedule<
		unknown,
		RevalidationError,
		VormaClient | NoInfer<Services>
	>;
	/** Optional root mount element; defaults to `#vorma-root`. */
	readonly rootElement?: HTMLElement;
	/** Optional Effect Clock for deterministic tests. */
	readonly clock?: Clock.Clock;
	/**
	 * Loads a browser module by its URL; defaults to `import(url)`.
	 * Intended for tests and custom loaders.
	 */
	readonly loadModuleFn?: (url: string) => Promise<unknown>;
};

/** Runtime operations exposed by the `VormaClient` Effect service. */
export type VormaClientService = {
	/** Shared Effect atom registry backing all reactive Vorma client state. */
	readonly registry: AtomRegistry.AtomRegistry;
	/** Navigates to a route or URL target with optional navigation behavior overrides. */
	readonly navigate: (
		target: NavTarget & NavOptions,
	) => Effect.Effect<NavResult, NavError>;
	/** Moves browser history by `delta` entries (`0` is a no-op; does not await `popstate`). */
	readonly go: (delta: number) => Effect.Effect<void, NavError>;
	/** Moves one entry back in browser history without awaiting `popstate`. */
	readonly back: () => Effect.Effect<void, NavError>;
	/** Moves one entry forward in browser history without awaiting `popstate`. */
	readonly forward: () => Effect.Effect<void, NavError>;
	/** Prefetches data and browser modules for a route or URL target. */
	readonly prefetch: (
		target: NavTarget,
	) => Effect.Effect<PrefetchResult, PrefetchError>;
	/** Encodes a typed navigation target into an href string without navigating. */
	readonly toHref: (
		target: NavTarget,
	) => Result.Result<string, InvalidTargetError>;
	/** Executes a typed query or mutation API endpoint call. */
	readonly callApiEndpoint: <const Call extends AnyApiEndpointCall>(
		call: Call & RejectUndeclaredOptions<Call>,
	) => Effect.Effect<ApiEndpointSuccess<Call>, ApiEndpointError<Call>>;
	/** Revalidates the active page and subscribed queries. */
	readonly revalidate: (options?: {
		readonly skipWorkIndicator?: boolean;
	}) => Effect.Effect<RevalidationResult, RevalidationError>;
	/** Invalidates matching client caches and optionally triggers revalidation. */
	readonly invalidateClientData: (
		options?: InvalidateClientDataOptions,
	) => Effect.Effect<RevalidationResult, RevalidationError>;
	/** Wraps an Effect so that it contributes to the global work indicator while running. */
	readonly trackWork: <A, E, R>(
		effect: Effect.Effect<A, E, R>,
	) => Effect.Effect<A, E, R>;
	/** Stream of observational client events such as settled API endpoint calls and reported failures. */
	readonly events: Stream.Stream<ClientEvent>;
	/** Subscribes to a stream of page targets and synchronizes them into the browser URL. */
	readonly syncUrl: <E, R>(
		options: SyncUrlOptions<E, R>,
	) => Effect.Effect<void, E | NavError, R>;
	/** Reads a point-in-time snapshot of all client state, or `Option.none()` before boot commits. */
	readonly getState: Effect.Effect<Option.Option<ClientState>>;
};

/**
 * Inert Vorma browser client definition created by an adapter's
 * `createVormaClient`. Launch `layer` (or acquire `boot` in a `Scope`) to boot
 * and run the client; closing the `Scope` disposes it cleanly.
 */
export type VormaClientDefinition<Services = never, ServicesError = never> = {
	/** Type-level carrier read by `vorma-build` to extract client `services` into `vorma.gen.ts`. */
	readonly _services?: () => Services;
	/** Scoped Effect `Layer` that boots the client and provides `VormaClient`, `AtomRegistry`, and `Services`. */
	readonly layer: Layer.Layer<
		VormaClient | AtomRegistry.AtomRegistry | Services,
		ClientBootError | ServicesError
	>;
	/** Scoped Effect that boots the client and returns `VormaClientService`. */
	readonly boot: Effect.Effect<
		VormaClientService,
		ClientBootError | ServicesError,
		Scope.Scope
	>;
};
