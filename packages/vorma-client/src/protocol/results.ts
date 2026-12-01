import type { RedirectStatus } from "./constants.js";
import type {
	AnyApiEndpointCall,
	AnyPatternMatch,
	ApiEndpointDeclaredErrorOf,
	ApiEndpointOutputOf,
	MutationApiEndpointCall,
	NavTarget,
	PageTarget,
	QueryApiEndpointCall,
	RejectUndeclaredOptions,
} from "./generated-types.js";
import type { BeforeLeaveFn, CancelPageCommit } from "./views.js";

/*
The public result, state, event, and option types for an instance-first Vorma
client. Asynchronous commands resolve to values with a `kind`.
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
	| {
			readonly kind: "declared-error";
			readonly declaredError: DeclaredError;
			readonly status: number;
	  }
	| {
			readonly kind: "rejection";
			readonly clientMsg: string;
			readonly status: number;
	  }
	| { readonly kind: "undeclared-failure"; readonly status: number }
	| {
			readonly kind: "client-loader-failure";
			readonly pattern: string;
			readonly status: number;
			readonly clientMsg: string;
			readonly cause: unknown;
	  }
	| {
			readonly kind: "render-failure";
			/**
			 * The pattern of the failing position; undefined when the position
			 * has no matched view, as for an error component that fails below the
			 * page's last position.
			 */
			readonly pattern: string | undefined;
			readonly status: number;
			readonly clientMsg: string;
			readonly cause: unknown;
	  }
	| {
			readonly kind: "boot-failure";
			readonly status: number;
			readonly clientMsg: string;
			readonly cause: unknown;
	  };

export type CommitReason = "boot" | "nav" | "popstate" | "revalidation" | "hmr";

/** The committed page. */
export type PageState = {
	readonly href: string;
	/** Undefined when the entry has none. */
	readonly historyState: unknown;
	readonly matches: ReadonlyArray<AnyPatternMatch>;
	readonly error: PageError | undefined;
	readonly commitReason: CommitReason;
};

/** A page's identity without its data, as client loaders receive it. */
export type PatternMatchSummary = {
	readonly pattern: string;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
	readonly input: unknown;
};

// Navigation

export type NavSource = "navigate" | "popstate" | "redirect";

export type NavResult =
	| { readonly kind: "committed"; readonly href: string }
	| { readonly kind: "unchanged"; readonly href: string }
	| { readonly kind: "superseded" }
	/** A transition hook or `commitPageFn` cancelled the commit. */
	| { readonly kind: "cancelled" }
	/** Another origin, a refused build, or a response that is not Vorma's. */
	| { readonly kind: "document-nav"; readonly href: string }
	| { readonly kind: "invalid-target"; readonly msg: string }
	| { readonly kind: "invalid-history-state"; readonly msg: string }
	| { readonly kind: "client-disposed" }
	| {
			readonly kind: "failure";
			readonly stage: "request" | "modules" | "commit" | "document";
			readonly cause: unknown;
	  };

export type PrefetchResult =
	| { readonly kind: "ready" }
	| { readonly kind: "invalid-target"; readonly msg: string }
	/** The committed page, or the page being navigated to. */
	| { readonly kind: "not-needed" }
	/** The read failed, was not Vorma's, or redirected. */
	| { readonly kind: "failed"; readonly cause: unknown }
	/** The signal aborted, or a revalidation or invalidation retired it. */
	| { readonly kind: "superseded" }
	| { readonly kind: "taken-by-nav" }
	| { readonly kind: "client-disposed" };

export type RevalidationFailureReason = "page" | "query" | "build-skew";

export type RevalidationResult =
	| { readonly kind: "revalidated" }
	| { readonly kind: "cancelled" }
	| {
			readonly kind: "failure";
			readonly reason: RevalidationFailureReason;
			readonly cause: unknown;
	  }
	| { readonly kind: "client-disposed" };

// Endpoint calls

type ApiEndpointCallResultCommon = { readonly callId: ApiEndpointCallId };

type ResponseMeta = {
	readonly status: number;
	readonly headers: Headers;
};

export type ApiEndpointCallResult<
	Call extends AnyApiEndpointCall = AnyApiEndpointCall,
> =
	| (ApiEndpointCallResultCommon &
			ResponseMeta & {
				readonly kind: "success";
				readonly output: ApiEndpointOutputOf<Call>;
			})
	| (ApiEndpointCallResultCommon &
			ResponseMeta & {
				readonly kind: "declared-error";
				readonly declaredError: ApiEndpointDeclaredErrorOf<Call>;
			})
	| (ApiEndpointCallResultCommon &
			ResponseMeta & {
				readonly kind: "rejection";
				readonly clientMsg: string;
			})
	| (ApiEndpointCallResultCommon &
			ResponseMeta & {
				readonly kind: "undeclared-failure";
			})
	| (ApiEndpointCallResultCommon & {
			readonly kind: "redirect";
			readonly href: string;
			readonly redirectStatus: RedirectStatus | undefined;
			readonly nav: Promise<NavResult>;
	  })
	/**
	 * The caller's `signal` aborted, or `invalidateClientData()` retired the
	 * generation of an in-flight query call. A call that ends this way publishes
	 * nothing, and no answer from before the end reaches the caller.
	 */
	| (ApiEndpointCallResultCommon & { readonly kind: "aborted" })
	/** A later call with the same `supersedeKey` replaced this call. */
	| (ApiEndpointCallResultCommon & { readonly kind: "superseded" })
	| { readonly kind: "invalid-input"; readonly msg: string }
	| (ApiEndpointCallResultCommon & {
			readonly kind: "transport-failure";
			readonly msg: string;
			readonly cause: unknown;
	  })
	| { readonly kind: "client-disposed" };

/**
 * The result of a mutation. `revalidation` is present when the mutation
 * scheduled a revalidation: it is absent with `skipAutoRevalidate`, and for a
 * call that failed before it was sent.
 */
export type MutationResult<
	Call extends AnyApiEndpointCall = AnyApiEndpointCall,
> = ApiEndpointCallResult<Call> & {
	readonly revalidation?: Promise<RevalidationResult>;
};

// State

export type BuildSkew = {
	readonly clientBuildId: string;
	/** The build that the server named; undefined when the refusing response did not name one. */
	readonly serverBuildId: string | undefined;
	readonly requestedHref: string;
	readonly requestKind: RequestKind;
	readonly status: number;
};

export type RequestKind =
	| "nav"
	| "prefetch"
	| "revalidation"
	| "query"
	| "mutation";

export type ClientState = {
	readonly page: PageState;
	readonly nav:
		| {
				readonly href: string;
				readonly source: NavSource;
				readonly skipWorkIndicator: boolean;
		  }
		| undefined;
	readonly lastNavResult: NavResult | undefined;
	readonly revalidation: {
		readonly lastResult: RevalidationResult | undefined;
	} & (
		| { readonly phase: "idle" }
		| { readonly phase: "scheduled"; readonly skipWorkIndicator: boolean }
		| { readonly phase: "running"; readonly skipWorkIndicator: boolean }
		/** A suspended demand awaits another trigger after failure or cancellation. */
		| { readonly phase: "suspended"; readonly skipWorkIndicator: boolean }
	);
	/** Prefetches that are preparing; they never count toward the work indicator. */
	readonly prefetches: ReadonlyArray<{ readonly href: string }>;
	readonly apiEndpointCalls: ReadonlyArray<{
		readonly callId: ApiEndpointCallId;
		readonly kind: "query" | "mutation";
		readonly method: string;
		readonly pattern: string;
		/** Known once the request is built. */
		readonly href: string | undefined;
		readonly phase: "preparing" | "sent";
		readonly skipWorkIndicator: boolean;
	}>;
	readonly workIndicator: { readonly visible: boolean };
	readonly buildSkew: BuildSkew | undefined;
};

export type FailureSource =
	| "boot"
	| "nav"
	| "revalidation"
	| "client-loader"
	| "client-output-cleanup"
	| "pattern-matching"
	| "render"
	| "hmr"
	| "link"
	| "listener";

export type ClientEvent =
	| {
			readonly kind: "api-endpoint-call-settled";
			readonly callId: ApiEndpointCallId;
			readonly result: ApiEndpointCallResult | MutationResult;
	  }
	| {
			readonly kind: "failure-reported";
			readonly source: FailureSource;
			readonly cause: unknown;
	  };

// Options

/**
 * Prepares each request that Vorma sends, for example to add a header. The
 * returned request replaces the one that Vorma built. A page read never
 * follows an HTTP redirect itself, whatever redirect mode the returned request
 * names. Endpoint calls do not support conditional request headers, such as
 * `If-None-Match`: an endpoint's `304 Not Modified` answer to one is a
 * `transport-failure`.
 */
export type PrepareRequestFn = (ctx: {
	readonly request: Request;
	readonly requestKind: RequestKind;
	readonly callId: ApiEndpointCallId | undefined;
}) => Request | Promise<Request>;

/**
 * Decides how each page commit happens. It must call `commit` or return
 * `CancelPageCommit` before it settles: a function that settles without either
 * fails the operation at the stage `"commit"`. The operation is committed as
 * soon as `commit` has run, so the function can wait afterward, for example
 * for an animation to end.
 */
export type CommitPageFn = (ctx: {
	readonly reason: Exclude<CommitReason, "boot" | "hmr">;
	readonly current: PageState;
	readonly next: PageState;
	/** Writes history, applies the document, and swaps the page, synchronously. */
	readonly commit: () => void;
	/**
	 * Aborts when the operation ends: when a newer operation supersedes it, and
	 * soon after `commit` has run, because the operation is then complete. Work
	 * that continues after `commit`, such as waiting for an animation to end,
	 * must not depend on this signal.
	 */
	readonly signal: AbortSignal;
}) => void | CancelPageCommit | Promise<void | CancelPageCommit>;

export type WorkIndicatorOptions = {
	/** Must be finite and between zero and 2,147,483,647 milliseconds. */
	readonly startDelayMillis: number;
	/** Must be finite and between zero and 2,147,483,647 milliseconds. */
	readonly stopDelayMillis: number;
	readonly skipNavs?: boolean;
	readonly skipRevalidations?: boolean;
	readonly skipApiEndpointCalls?: boolean;
};

export type RevalidateOnWindowFocusOptions = {
	/**
	 * A window focus revalidates a page that was prepared at least this long
	 * ago. Must be finite and zero or more; boot fails otherwise.
	 */
	readonly focusRevalidateStaleMillis: number;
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
	readonly skipWorkIndicator?: boolean;
	/** Forces a server round trip even when only explicitly declared client-only query parameters changed. */
	readonly forceServerPreparation?: boolean;
};

/** The committed state and prior committed state delivered to a state listener. */
export type ClientStateChange = {
	readonly state: ClientState;
	readonly previousState: ClientState | undefined;
};

/** How a synchronization navigates to each target. */
export type UrlSyncOptions = {
	/** A target waits this long before it navigates; a newer target replaces it. Positive delays must be finite and at most 2,147,483,647 milliseconds. Omitted or nonpositive delays navigate immediately. */
	readonly debounceMillis?: number;
	/** Replaces the history entry; true when omitted. */
	readonly replace?: boolean;
	/**
	 * Scrolls to the top after each synchronized navigation when true. When
	 * omitted, the page keeps its scroll position, unlike `navigate`, because a
	 * synchronized URL follows the state of a page that the user stays on.
	 */
	readonly scrollToTop?: boolean;
	/** Scrolls to a target's hash when true. When omitted, the page keeps its scroll position. */
	readonly scrollToHash?: boolean;
	/** Keeps the synchronized navigations out of the work indicator when true; they count when omitted. */
	readonly skipWorkIndicator?: boolean;
};

export type UrlSync = {
	/** A new target replaces the pending one. A target equal to the committed or pending href starts nothing. */
	readonly setTarget: (target: PageTarget) => void;
	readonly stop: () => void;
};

/** Options for `watchQuery` and `useQuery` post-settlement caching. */
export type WatchQueryOptions = {
	/**
	 * Retains a settled query answer for this many milliseconds so that later
	 * watchers for the same query reuse it immediately; expired entries serve
	 * stale data while revalidating in the background unless
	 * `staleWhileRevalidate` is `false`. Applications that change session or
	 * viewer identity in `prepareRequestFn` must call `invalidateClientData()`
	 * so that cached answers from the previous identity are retired.
	 */
	readonly staleTimeMillis?: number;
	/** Defaults to true. Set to false to wait for fresh data when a cached answer expires. */
	readonly staleWhileRevalidate?: boolean;
};

/** Options for scoped `invalidateClientData`. */
export type InvalidateClientDataOptions = {
	/** Evicts retained pages matching any of these path+search destinations. */
	readonly destinations?: ReadonlyArray<string>;
	/** Evicts retained pages with a matched route chain that includes any of these patterns. */
	readonly patterns?: ReadonlyArray<string>;
	/** Evicts cached query answers matching any of these API endpoint patterns. */
	readonly endpoints?: ReadonlyArray<string>;
	/** Skips revalidating the current page and active queries after evicting retained data. */
	readonly skipRevalidate?: boolean;
};

/** The options that do not involve a renderer's components. */
export type CoreOptions = {
	readonly prepareRequestFn?: PrepareRequestFn;
	readonly beforeLeaveFn?: BeforeLeaveFn;
	readonly commitPageFn?: CommitPageFn;
	readonly workIndicator?: WorkIndicatorOptions;
	readonly revalidateOnWindowFocus?: RevalidateOnWindowFocusOptions;
};

export type BootResult =
	| { readonly kind: "booted" }
	| {
			readonly kind: "failure";
			readonly msg: string;
			readonly cause: unknown;
	  };

/** An instance-first Vorma browser client. */
export type VormaClient = {
	readonly boot: () => Promise<BootResult>;
	readonly dispose: () => void;
	/** The client's committed state, or undefined before the first page commits. */
	readonly getState: () => ClientState | undefined;
	/** Calls the listener after each state change. */
	readonly subscribe: (
		listener: (change: ClientStateChange) => void,
	) => () => void;
	/** Calls the listener for each settled endpoint call and each reported failure. */
	readonly subscribeEvents: (
		listener: (event: ClientEvent) => void,
	) => () => void;
	/** Navigates to an application page target or raw href. */
	readonly navigate: (target: NavTarget & NavOptions) => Promise<NavResult>;
	/** Prepares a destination ahead of navigation. */
	readonly prefetch: (
		target: NavTarget & { readonly signal?: AbortSignal },
	) => Promise<PrefetchResult>;
	/** Encodes a navigation target into an href using this client's deployment skew-protection configuration. */
	readonly toHref: (
		target: NavTarget,
	) =>
		| { readonly kind: "href"; readonly href: string }
		| { readonly kind: "invalid-target"; readonly msg: string };
	/** Calls a declared API endpoint. */
	readonly callApiEndpoint: <const Call extends AnyApiEndpointCall>(
		call: Call & RejectUndeclaredOptions<Call>,
	) => Promise<
		Call extends MutationApiEndpointCall
			? MutationResult<Call>
			: ApiEndpointCallResult<Call>
	>;
	/** Watches a query endpoint until stopped. */
	readonly watchQuery: (
		call: QueryApiEndpointCall | undefined,
		options?: WatchQueryOptions,
	) => WatchedQuery;
	/** Reads the current page and watched queries again and resolves when fresh data commits. */
	readonly revalidate: (options?: {
		readonly skipWorkIndicator?: boolean;
	}) => Promise<RevalidationResult>;
	/** Retires cached page and query data globally or by scope, and revalidates unless skipped. */
	readonly invalidateClientData: (
		options?: InvalidateClientDataOptions,
	) => Promise<RevalidationResult>;
	/** Synchronizes the browser URL with application state targets. */
	readonly createUrlSync: (options?: UrlSyncOptions) => UrlSync;
	/** Includes an application promise in this client's work indicator until settlement and returns the same promise. */
	readonly includeInWorkIndicator: <Value>(
		promise: Promise<Value>,
	) => Promise<Value>;
};

/** The state of a watched query. */
export type WatchedQueryState = {
	/** The most recent settled result, kept while a newer request is in flight. */
	readonly result: ApiEndpointCallResult | undefined;
	readonly isFetching: boolean;
};

export type WatchedQuery = {
	readonly getState: () => WatchedQueryState;
	readonly subscribe: (
		listener: (state: WatchedQueryState) => void,
	) => () => void;
	/** A new call replaces the current one; `undefined` stops fetching until a call is set. */
	readonly setCall: (call: QueryApiEndpointCall | undefined) => void;
	/** Updates caching options for future reads without discarding the current result. */
	readonly setOptions: (options: WatchQueryOptions | undefined) => void;
	readonly refetch: () => void;
	/** Vorma stops fetching, and revalidation stops waiting for this query. */
	readonly stop: () => void;
};
