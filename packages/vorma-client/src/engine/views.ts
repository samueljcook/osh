import type * as Effect from "effect/Effect";
import type * as Option from "effect/Option";
import type * as Scope from "effect/Scope";
import type {
	ClientServices,
	NotFoundViewPattern,
	NotFoundViewServerOutput,
	OrUndefined,
	PatternMatch,
	ViewChildDeclaredErrorOf,
	ViewClientOutputOf,
	ViewInputOf,
	ViewPattern,
	ViewServerLoaderPattern,
	ViewServerOutputOf,
} from "../protocol/generated-types.ts";
import type { VormaClient } from "./coordinator.ts";
import type {
	CommitReason,
	PageError,
	PageState,
	PatternMatchSummary,
} from "./types.ts";

/**
 * Return `CancelPageCommit` from `beforeLeave`, `beforePageCommit`, or
 * `commitPageFn` to cancel a page commit. The page swap does not happen, and
 * the operation succeeds with `{ kind: "cancelled" }`.
 */
export const CancelPageCommit: unique symbol = Symbol(
	"@vorma/client/CancelPageCommit",
);

/** Type of the `CancelPageCommit` sentinel symbol. */
export type CancelPageCommit = typeof CancelPageCommit;

/**
 * Context passed to a view's `clientLoader`. A client loader runs inside an
 * Effect `Scope` owned by its output lifetime (kept alive while any committed
 * frame or `staleTimeMillis` cache entry retains the output, and closed strictly
 * after departing views unmount). Fiber interruption cancels preparation work
 * if the navigation is superseded or fails before committing.
 */
export type ClientLoaderCtx<Pattern extends ViewPattern = ViewPattern> = {
	/** Destination URL being prepared. */
	readonly href: string;
	/** History state associated with the target entry, or `undefined` when absent. */
	readonly historyState: unknown;
	/** Route pattern of this view position. */
	readonly pattern: Pattern;
	/** Decoded named path parameters for this view position. */
	readonly params: PatternMatch<Pattern>["params"];
	/** Decoded splat path segments for this view position. */
	readonly splatValues: ReadonlyArray<string>;
	/** Decoded search and route input for this view position. */
	readonly input: ViewInputOf<Pattern>;
	/** Pattern matches that are already known on the client before the server response arrives. */
	readonly knownPatternMatches: ReadonlyArray<PatternMatchSummary>;
	/** Effect that resolves with the full list of server-confirmed pattern matches. */
	readonly serverConfirmedPatternMatches: Effect.Effect<
		ReadonlyArray<PatternMatchSummary>
	>;
	/** Succeeds when the server confirms this position; remains pending until interrupted if the server does not. */
	readonly serverOutput: Effect.Effect<ViewServerOutputOf<Pattern>>;
	/** Succeeds with `Option.some(output)` for another confirmed position, or `Option.none()` when absent. */
	readonly getServerOutput: <Target extends ViewServerLoaderPattern>(
		pattern: Target,
	) => Effect.Effect<Option.Option<ViewServerOutputOf<Target>>>;
	/**
	 * Acquires or reuses a keyed long-lived resource (such as a layout-level
	 * workspace subscription). While any committed frame or retained cache entry
	 * holds `key`, subsequent loader runs receive the existing value without
	 * re-running `acquire`. When the final hold releases, Vorma closes the
	 * resource's `Scope` after departing views unmount.
	 */
	readonly retainResource: <Value, E = never, R = never>(input: {
		readonly key: string;
		readonly acquire: Effect.Effect<Value, E, Scope.Scope | R>;
	}) => Effect.Effect<Value, E, R>;
};

/** Effect-returning client loader function for a view position. */
export type ClientLoaderFn<
	Pattern extends ViewPattern = ViewPattern,
	ClientOutput = unknown,
	// oxlint-disable-next-line typescript/no-redundant-type-constituents -- ClientServices is augmented in generated app types.
	R = Scope.Scope | VormaClient | ClientServices,
> = (ctx: ClientLoaderCtx<Pattern>) => Effect.Effect<ClientOutput, unknown, R>;

/** Context passed to a `beforeLeave` pre-flight navigation guard. */
export type BeforeLeaveCtx = {
	/** Whether the leave was triggered by programmatic navigation or browser history traversal. */
	readonly reason: "nav" | "popstate";
	/** Committed page state before leaving. */
	readonly current: PageState;
	/** Destination URL that the navigation targets. */
	readonly destinationHref: string;
};

/**
 * Pre-flight guard invoked before server preparation starts for a navigation
 * or history traversal. Succeeding with `CancelPageCommit` cancels the
 * navigation without sending a network request.
 */
// oxlint-disable-next-line typescript/no-redundant-type-constituents -- ClientServices is augmented in generated app types.
export type BeforeLeaveFn<R = VormaClient | ClientServices> = (
	ctx: BeforeLeaveCtx,
) => Effect.Effect<void | CancelPageCommit, unknown, R>;

/** Context passed to a `beforePageCommit` transition hook. */
export type BeforePageCommitCtx = {
	/** Cause of the pending page commit. */
	readonly reason: Exclude<CommitReason, "boot">;
	/** The view is in the current page only, the next page only, or both. */
	readonly presence: "leaving" | "arriving" | "staying";
	/** Page state committed before this transition. */
	readonly current: PageState;
	/** Prepared page state that will commit if the hook does not cancel. */
	readonly next: PageState;
};

/**
 * Hook invoked before a page commit for each view in the current or next page
 * that defines `beforePageCommit`. Succeeding with `CancelPageCommit` cancels
 * the commit and restores browser history for a cancelled traversal.
 */
// oxlint-disable-next-line typescript/no-redundant-type-constituents -- ClientServices is augmented in generated app types.
export type BeforePageCommitFn<R = VormaClient | ClientServices> = (
	ctx: BeforePageCommitCtx,
) => Effect.Effect<void | CancelPageCommit, unknown, R>;

const VIEW_MARKER: unique symbol = Symbol("@vorma/client/View");

/**
 * Single generic view definition shared by first-party and custom renderer
 * adapters. `Component` is the component type of the application's renderer.
 *
 * @vormaViewDef The build identifies view definitions through this declaration.
 */
export type ViewDef<
	Pattern extends ViewPattern = ViewPattern,
	ClientOutput = unknown,
	Component = unknown,
> = {
	/** Route pattern matched by this view definition. */
	readonly pattern: Pattern;
	/** Absent for a pass-through view, which renders only its `Outlet`. */
	readonly component?: Component;
	/** Optional error boundary component rendered inside this view's `Outlet` when an immediate child fails. */
	readonly childErrorComponent?: Component;
	/** Optional client loader executed during page preparation for this view position. */
	readonly clientLoader?: (
		ctx: never,
	) => Effect.Effect<ClientOutput, unknown, any>;
	/** Optional pre-flight guard run before leaving a committed page that contains this view. */
	readonly beforeLeave?: BeforeLeaveFn<any>;
	/** Optional hook run before committing a page transition involving this view. */
	readonly beforePageCommit?: BeforePageCommitFn<any>;
	/**
	 * Opts this view position into destination page output retention for up to
	 * this many milliseconds. A page is retained only when every position in its
	 * matched route chain declares `staleTimeMillis`, using the minimum duration
	 * across all positions in the chain.
	 */
	readonly staleTimeMillis?: number;
};

/** Options accepted by a renderer adapter's `createView`. */
export type ViewOptions<
	Pattern extends ViewPattern = ViewPattern,
	ErrorComponent = unknown,
> = {
	/** Route pattern matched by this view. */
	readonly pattern: Pattern;
	/** Renders in place of a failed immediate child, inside this view's `Outlet`. */
	readonly childErrorComponent?: ErrorComponent;
	/** Optional pre-flight guard run before leaving a committed page that contains this view. */
	readonly beforeLeave?: BeforeLeaveFn;
	/** Optional hook run before committing a page transition involving this view. */
	readonly beforePageCommit?: BeforePageCommitFn;
	/**
	 * Opts this view position into destination page output retention for up to
	 * this many milliseconds. Every position in the matched route chain must
	 * declare `staleTimeMillis` for the page to be retained, using the minimum
	 * declared duration across the chain.
	 */
	readonly staleTimeMillis?: number;
};

/** What a view's component receives for `Pattern` and its own `ClientOutput`. */
export type ViewProps<Pattern extends ViewPattern, ClientOutput, Outlet> = Omit<
	RendererNeutralViewProps<Pattern, Outlet>,
	"clientOutput"
> & {
	/** Value returned by this view's `clientLoader`, or `undefined` when the view defines none. */
	readonly clientOutput: ClientOutput;
};

/** Helper type for an error component receiving a view's child declared errors. */
export type ChildErrorProps<Pattern extends ViewPattern> = {
	/** Error raised by the failed immediate child position. */
	readonly error: PageError<ViewChildDeclaredErrorOf<Pattern>>;
};

/**
 * A view as the core reads it. `Component` is the component type of the
 * application's renderer, which the core never inspects. A definition without
 * a component is a pass-through view.
 */
export type RendererNeutralViewDef<Component = unknown> = {
	/** Route pattern matched by this view definition. */
	readonly pattern: string;
	/** Absent for a pass-through view, which renders only its `Outlet`. */
	readonly component?: Component;
	/** Optional error boundary component rendered when an immediate child fails. */
	readonly childErrorComponent?: Component;
	/** Optional client loader executed during page preparation for this view position. */
	readonly clientLoader?: (
		ctx: ClientLoaderCtx,
	) => Effect.Effect<unknown, unknown, any>;
	/** Optional pre-flight guard run before leaving a committed page that contains this view. */
	readonly beforeLeave?: BeforeLeaveFn<any>;
	/** Optional hook run before committing a page transition involving this view. */
	readonly beforePageCommit?: BeforePageCommitFn<any>;
	/** Optional duration in milliseconds to retain a successful leaf navigation result for reuse. */
	readonly staleTimeMillis?: number;
};

/** Marks a view definition so that a module's default export can be recognized as a view. */
export function brandRendererNeutralView<Def extends object>(def: Def): Def {
	Object.defineProperty(def, VIEW_MARKER, { value: true });
	return def;
}

/** Returns whether `value` was branded as a view definition by `brandRendererNeutralView`. */
export function checkRendererNeutralView(
	value: unknown,
): value is RendererNeutralViewDef {
	return (
		typeof value === "object" &&
		value !== null &&
		Object.hasOwn(value, VIEW_MARKER)
	);
}

/** Context passed to a dedicated not-found view's `clientLoader`. */
export type NotFoundClientLoaderCtx = {
	/** Destination URL being prepared. */
	readonly href: string;
	/** History state associated with the target entry, or `undefined` when absent. */
	readonly historyState: unknown;
	/** Reserved wire identity of the not-found view. */
	readonly pattern: NotFoundViewPattern;
	/** Empty dynamic params record. */
	readonly params: Readonly<Record<never, string>>;
	/** Empty splat segments array. */
	readonly splatValues: ReadonlyArray<string>;
	/** Always `undefined` because the not-found view takes no declared search input. */
	readonly input: undefined;
	/** Pattern matches already known on the client before the server response arrives. */
	readonly knownPatternMatches: ReadonlyArray<PatternMatchSummary>;
	/** Effect that resolves with the full list of server-confirmed pattern matches. */
	readonly serverConfirmedPatternMatches: Effect.Effect<
		ReadonlyArray<PatternMatchSummary>
	>;
	/** Succeeds with the server not-found loader output, or `undefined` when client-only. */
	readonly serverOutput: Effect.Effect<NotFoundViewServerOutput>;
	/** Succeeds with `Option.some(output)` for another confirmed position, or `Option.none()` when absent. */
	readonly getServerOutput: <Target extends ViewServerLoaderPattern>(
		pattern: Target,
	) => Effect.Effect<Option.Option<ViewServerOutputOf<Target>>>;
	/** Acquires or reuses a keyed long-lived resource. */
	readonly retainResource: <Value, E = never, R = never>(input: {
		readonly key: string;
		readonly acquire: Effect.Effect<Value, E, Scope.Scope | R>;
	}) => Effect.Effect<Value, E, R>;
};

/** Effect-returning client loader function for the dedicated not-found view. */
export type NotFoundClientLoaderFn<
	ClientOutput = unknown,
	// oxlint-disable-next-line typescript/no-redundant-type-constituents -- ClientServices is augmented in generated app types.
	R = Scope.Scope | VormaClient | ClientServices,
> = (ctx: NotFoundClientLoaderCtx) => Effect.Effect<ClientOutput, unknown, R>;

/** Generic definition of the dedicated not-found view. */
export type NotFoundViewDef<ClientOutput = unknown, Component = unknown> = {
	/** Reserved wire identity of the dedicated not-found view. */
	readonly pattern: NotFoundViewPattern;
	/** Component rendered for the dedicated not-found view. */
	readonly component?: Component;
	/** Optional client loader executed during page preparation for the not-found view. */
	readonly clientLoader?: (
		ctx: never,
	) => Effect.Effect<ClientOutput, unknown, any>;
	/** Optional pre-flight guard run before leaving a committed not-found page. */
	readonly beforeLeave?: BeforeLeaveFn<any>;
	/** Optional hook run before committing a page transition involving the not-found view. */
	readonly beforePageCommit?: BeforePageCommitFn<any>;
	/** Optional duration in milliseconds to retain a not-found page result for reuse. */
	readonly staleTimeMillis?: number;
};

/** Options accepted by a renderer adapter's `createNotFoundView`. */
export type NotFoundViewOptions = {
	/** Optional pre-flight guard run before leaving a committed not-found page. */
	readonly beforeLeave?: BeforeLeaveFn;
	/** Optional hook run before committing a page transition involving the not-found view. */
	readonly beforePageCommit?: BeforePageCommitFn;
	/** Optional duration in milliseconds to retain a not-found page result for reuse. */
	readonly staleTimeMillis?: number;
};

/** Props passed to a dedicated not-found view component. */
export type NotFoundViewProps<ClientOutput, Outlet> = {
	/** Reserved wire identity of the dedicated not-found view. */
	readonly pattern: NotFoundViewPattern;
	/** Empty dynamic params record. */
	readonly params: Readonly<Record<never, string>>;
	/** Empty splat segments array. */
	readonly splatValues: ReadonlyArray<string>;
	/** Always `undefined` because the not-found view takes no declared search input. */
	readonly input: undefined;
	/** Output returned by the server not-found loader, or `undefined` when client-only. */
	readonly serverOutput: NotFoundViewServerOutput;
	/** Value returned by the not-found view's `clientLoader`, or `undefined` when absent. */
	readonly clientOutput: ClientOutput;
	/** Renderer-specific outlet element or component. */
	readonly Outlet: Outlet;
};

/** The data that a view's component reads. */
export type RendererNeutralViewProps<Pattern extends ViewPattern, Outlet> = {
	/** Route pattern of this view position. */
	readonly pattern: Pattern;
	/** Decoded named path parameters for this view position. */
	readonly params: PatternMatch<Pattern>["params"];
	/** Decoded splat path segments for this view position. */
	readonly splatValues: ReadonlyArray<string>;
	/** Decoded search and route input for this view position. */
	readonly input: ViewInputOf<Pattern>;
	/** Output returned by this view position's server loader. */
	readonly serverOutput: ViewServerOutputOf<Pattern>;
	/** Output returned by this view position's client loader, or `undefined` when absent. */
	readonly clientOutput: OrUndefined<ViewClientOutputOf<Pattern>>;
	/** Renderer-specific outlet element or component that renders the matched child view. */
	readonly Outlet: Outlet;
};
