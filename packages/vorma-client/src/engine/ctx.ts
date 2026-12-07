import type * as Deferred from "effect/Deferred";
import type * as Effect from "effect/Effect";
import type * as Exit from "effect/Exit";
import type * as PubSub from "effect/PubSub";
import type * as AtomRegistry from "effect/reactivity/AtomRegistry";
import type * as Scope from "effect/Scope";
import type { ActivityTracker } from "primitives-ts/async-work/activity-indicator";
import type { HistoryPosition } from "../dom/history.ts";
import type { ScrollPosition } from "../dom/scroll.ts";
import type { ClientCache } from "./client-cache.ts";
import type { ClientLoaderRegistry } from "./client-loaders.ts";
import type { KeyedResourceRecord } from "./client-output-resources.ts";
import type { CoreState } from "./core-state.ts";
import type {
	NavError,
	QueryEndpointError,
	RevalidationError,
} from "./errors.ts";
import type { PrefetchEntry } from "./prefetch.ts";
import type { Preparation, PreparedPage } from "./prepare.ts";
import type { ClientRuntime } from "./runtime.ts";
import type {
	ClientEvent,
	CoreOptions,
	NavResult,
	NavSource,
	PendingNav,
	QueryEndpointSuccess,
	RevalidationResult,
	VormaClientService,
} from "./types.ts";

/** What the core needs from a renderer adapter. */
export type RendererBinding = {
	/** Mounts the application's root with the renderer and returns the function that unmounts it. */
	readonly mountRoot: (rootElement: HTMLElement) => () => void;
	/**
	 * Optional frame presentation bridge. Synchronous renderers can wrap
	 * `apply`; asynchronous renderers (such as React or Effect UI) can
	 * omit it and call `markFrameCommitted(revision)` after presenting.
	 */
	readonly presentFrame?: (apply: () => void) => void;
	/**
	 * Declares whether the renderer notifies `markFrameCommitted(revision)`
	 * asynchronously after `presentFrame` returns so departing output resources
	 * remain open until unmount completes.
	 */
	readonly commitNotification?: "sync" | "async";
};

export type RendererOwnership =
	| { readonly kind: "unmounted" }
	| { readonly kind: "mounting" }
	| { readonly kind: "mounted"; readonly unmountFn: () => void }
	| { readonly kind: "closing"; readonly finishFn: () => void }
	| { readonly kind: "closed" };

export type BootMetadata = {
	readonly clientBuildId: string;
	readonly devMode: boolean;
};

export type RevalidationExit = Exit.Exit<RevalidationResult, RevalidationError>;
export type NavExit = Exit.Exit<NavResult, NavError>;

export type Waiter = (exit: RevalidationExit) => void;

export type FreshnessDemand = {
	readonly afterSequence: number;
	readonly skipWorkIndicator: boolean;
	readonly queryReads: ReadonlySet<symbol>;
	readonly page:
		| { readonly kind: "awaiting" }
		| { readonly kind: "read"; readonly sequence: number };
	readonly waiters: ReadonlyArray<Waiter>;
};

/**
 * What executes a running freshness attempt: the independent revalidation
 * runner reading the committed page, or an active navigation settling the
 * demand when its destination commits.
 */
export type AttemptExecutor = "revalidation" | "navigation";

export type FreshnessAttempt =
	| { readonly phase: "idle" }
	| {
			readonly phase: "running";
			readonly executor: AttemptExecutor;
			readonly coveredSequence: number;
			readonly renewal: "original" | "renewed";
			readonly waiters: ReadonlyArray<Waiter>;
	  }
	| {
			readonly phase: "awaiting-queries";
			readonly waiters: ReadonlyArray<Waiter>;
	  }
	| { readonly phase: "failed"; readonly coveredSequence: number };

export type FreshnessFacts = {
	/** Every registered demand advances this quantitative ordering value. */
	readonly epoch: number;
	readonly state:
		| { readonly kind: "idle" }
		| {
				readonly kind: "outstanding";
				readonly demand: FreshnessDemand;
				readonly attempt: FreshnessAttempt;
		  };
};

export type NavIntent = {
	/** The absolute destination, including its hash. */
	readonly href: string;
	readonly historyState: unknown;
	readonly scrollToTop: boolean | undefined;
	readonly scrollToHash: boolean | undefined;
	readonly skipWorkIndicator: boolean;
	readonly forceServerPreparation?: boolean | undefined;
};

export type EntryLocation = {
	readonly position: HistoryPosition | undefined;
	readonly navigationIndex: number | undefined;
};

export type DepartedEntryLocation = EntryLocation & {
	readonly entryKey: string | undefined;
};

export type ArrivedEntryLocation = EntryLocation & {
	readonly href: string;
	readonly entryKey: string | undefined;
};

export type UnsettledTraversal = {
	readonly departed: EntryLocation;
	readonly arrived: ArrivedEntryLocation;
};

export type CandidateRole =
	| { readonly kind: "push"; readonly source: "navigate" | "redirect" }
	| { readonly kind: "replace"; readonly source: "navigate" | "redirect" }
	| {
			readonly kind: "traversal";
			readonly departed: EntryLocation;
			readonly arrived: ArrivedEntryLocation;
			readonly restoreScroll: ScrollPosition | undefined;
	  }
	| {
			readonly kind: "redirected-traversal";
			readonly departed: EntryLocation;
			readonly arrived: ArrivedEntryLocation;
	  };

type CandidateCompletion =
	| {
			readonly kind: "pending";
			waiter: Deferred.Deferred<NavExit> | undefined;
	  }
	| {
			readonly kind: "accepted";
			readonly exit: NavExit;
			waiter: Deferred.Deferred<NavExit> | undefined;
	  }
	| { readonly kind: "ended"; readonly exit: NavExit };

type PreparationOwnership =
	| { readonly kind: "vacant" }
	| { readonly kind: "owned"; readonly preparation: Preparation };

/** One navigation attempt in flight. At most one navigation candidate occupies the slot. */
export type Candidate = {
	readonly scope: Scope.Closeable;
	role: CandidateRole;
	intent: NavIntent;
	readonly generation: number;
	/** Preserves an uncommitted browser `popstate` traversal when a push or replace navigation supersedes it before commit. */
	readonly unsettledTraversal: UnsettledTraversal | undefined;
	preparation: PreparationOwnership;
	completion: CandidateCompletion;
};

/** An active revalidation run managed independently from `navMachine`. */
export type ActiveRevalidation = {
	readonly scope: Scope.Closeable;
	readonly generation: number;
	readonly skipWorkIndicator: boolean;
	readonly href: string;
	readonly historyState: unknown;
};

export type NavMachine =
	| { readonly kind: "idle" }
	| { readonly kind: "running"; readonly candidate: Candidate }
	| {
			readonly kind: "leaving-document";
			readonly nav: PendingNav;
			readonly unsettledTraversal: UnsettledTraversal;
	  }
	| {
			readonly kind: "returning-history";
			readonly departed: DepartedEntryLocation;
			readonly phase: "initiating" | "awaiting-popstate";
	  }
	| { readonly kind: "disposed" };

export type RetainedOutputs = {
	readonly prepared: PreparedPage;
	readonly expiresAt: number;
};

export type CachedQueryAnswer = {
	readonly requestOptions: object;
	readonly pattern: string;
	readonly exit: Exit.Exit<QueryEndpointSuccess, QueryEndpointError>;
	readonly settledAt: number;
	readonly generation: number;
	readonly epoch: number;
	readonly cacheEpoch: number;
};

/** In-flight query fetch shared across mounted `createQueryAtom` instances with the same cache key. */
export type SharedQueryFetch = {
	readonly pattern: string;
	readonly listeners: Set<
		(exit: Exit.Exit<QueryEndpointSuccess, QueryEndpointError>) => void
	>;
	readonly includeWork: () => void;
	readonly cancel: () => void;
};

export type PendingOutputRelease = {
	readonly revision: number;
	readonly release: () => void;
};

/** Mounted `createQueryAtom` handle registered on `ctx.activeQueries`. */
export type ActiveQueryHandle = {
	readonly getPattern: () => string | undefined;
	readonly refresh: () => Effect.Effect<RevalidationExit>;
	readonly stop: () => void;
};

export type ClientCtx = {
	/** The public Effect client service bound to this context. */
	client: VormaClientService | undefined;
	/**
	 * Immediately starts a replace navigation triggered by a server redirect
	 * and returns an Effect that awaits its outcome.
	 */
	readonly startRedirectNav: (input: {
		readonly href: string;
		readonly skipWorkIndicator: boolean;
		readonly read: "shared" | "own";
	}) => Effect.Effect<NavResult, NavError>;
	readonly options: CoreOptions<any, any>;
	readonly renderer: RendererBinding;
	/** Effect v4 structured concurrency runtime owned by this client. */
	readonly runtime: ClientRuntime;
	/** The application's lifetime `Scope`. */
	readonly scope: Scope.Closeable;
	/** Output resources outlive preparation and remain available during renderer teardown. */
	readonly outputResourceScope: Scope.Closeable;
	/** Long-lived keyed resources acquired via `ctx.retainResource`. */
	readonly retainedResources: Map<string, KeyedResourceRecord>;
	releaseFrameOutputs: () => void;
	/** Outgoing frame outputs waiting for renderer post-commit notification before release. */
	readonly pendingOutputReleases: Array<PendingOutputRelease>;
	/** Per-application `AtomRegistry` holding `coreStateAtom`, projections, and app atoms. */
	readonly registry: AtomRegistry.AtomRegistry;
	/** Authoritative mirror of `coreStateAtom` readable even after `registry.dispose()`. */
	coreState: CoreState;
	/** True once `dispose()` begins tearing down the client and its `AtomRegistry`. */
	disposed: boolean;
	/** Unbounded PubSub backing `observeClientEvents()` streams. */
	readonly eventsPubSub: PubSub.PubSub<ClientEvent>;
	readonly eventListeners: Set<(event: ClientEvent) => void>;
	/** Called whenever a navigation of any source starts so that URL synchronization can cancel a pending target. */
	readonly navStartListeners: Set<(source: NavSource) => void>;
	readonly loaders: ClientLoaderRegistry;
	readonly retainedOutputs: ClientCache<RetainedOutputs>;
	readonly prefetchEntries: Map<string, PrefetchEntry>;
	readonly queryCache: ClientCache<CachedQueryAnswer>;
	/** Per-endpoint cache invalidation epochs so late pre-invalidation responses never overwrite newer cache entries. */
	readonly endpointCacheEpochs: Map<string, number>;
	/** In-flight query fetches shared across concurrent `createQueryAtom` mounts. */
	readonly sharedQueryFetches: Map<string, SharedQueryFetch>;
	/** Per-client application work tracker backed by `primitives-ts/async-work/activity-indicator`. */
	readonly applicationActivity: ActivityTracker;
	/** Per-client pointer modality. */
	pointerModality: "touch" | "other";
	/** Per-client deduplication of recorded revalidation exits. */
	readonly recordedRevalidationExits: WeakSet<RevalidationExit>;
	bootMetadata:
		| {
				readonly kind: "unread";
				readonly deferred: Deferred.Deferred<boolean>;
		  }
		| { readonly kind: "read"; readonly metadata: BootMetadata }
		| { readonly kind: "unavailable" };
	/** Completes true once boot finishes cleanly, or false on boot failure or disposal. */
	readonly bootSettled: Deferred.Deferred<boolean>;
	lastSequence: number;
	generation: number;
	frameRevision: number;
	scrollApplication:
		| { readonly kind: "unavailable" }
		| { readonly kind: "pending"; readonly revision: number }
		| { readonly kind: "applied"; readonly revision: number };
	navMachine: NavMachine;
	activeRevalidation: ActiveRevalidation | undefined;
	freshness: FreshnessFacts;
	rendererOwnership: RendererOwnership;
	/** Mounted `createQueryAtom` handles refreshed on revalidation or invalidation. */
	readonly activeQueries: Set<ActiveQueryHandle>;
	/** The endpoint calls that are unfinished, by supersede key. */
	readonly runsBySupersedeKey: Map<string, EndpointRun>;
	readonly endpointRuns: Set<EndpointRun>;
	lastSkewKey: string | undefined;
};

export type EndpointInterruption =
	| "superseded"
	| "caller-interrupted"
	| "generation-retired"
	| "disposed";

export type EndpointRun = {
	readonly interrupt: (
		cause: EndpointInterruption,
		options?: { readonly deferSettle?: boolean },
	) => (() => void) | undefined;
	readonly endsWithGeneration: boolean;
};
