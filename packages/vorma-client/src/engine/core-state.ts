import type * as Exit from "effect/Exit";
import * as Option from "effect/Option";
import type { HistoryPosition } from "../dom/history.ts";
import type { ScrollTarget } from "../dom/scroll.ts";
import type { AnyPatternMatch } from "../protocol/generated-types.ts";
import type { SearchObjectShape } from "../protocol/search.ts";
import type { ClientOutputResources } from "./client-output-resources.ts";
import type { NavError } from "./errors.ts";
import type { PreparedPage } from "./prepare.ts";
import type {
	ActiveApiEndpointCall,
	BuildSkew,
	CommitReason,
	NavResult,
	PageError,
	PendingNav,
	RevalidationState,
} from "./types.ts";
import type { RendererNeutralViewDef } from "./views.ts";

export type Lifecycle =
	| "pre-boot"
	| "booting"
	| "ready"
	| "boot-failed"
	| "disposed";

/** One matched position of a committed page, with the data that its view reads. */
export type RouteEntry = {
	readonly pattern: string;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
	/** The search that the server parsed for the position; undefined when the position has none. */
	readonly input: unknown;
	/** The view's client definition; undefined for a view without one. */
	readonly view: RendererNeutralViewDef | undefined;
	readonly serverOutput: unknown;
	/** Undefined when the view has no client loader, or its loader failed or did not run. */
	readonly clientOutput: unknown;
	readonly clientOutputResources?: ClientOutputResources | undefined;
	/** The public form of this entry, which keeps its identity while the entry's values are unchanged. */
	readonly match: AnyPatternMatch;
};

/** A page's failure and the position of the first position that cannot render. */
export type FrameError = {
	/** Zero-based index of the first route position that failed. */
	readonly positionIndex: number;
	/** Route pattern at `positionIndex`, or `undefined` when unavailable (such as a boot failure). */
	readonly pattern: string | undefined;
	/** Structured page error value rendered by the active error component. */
	readonly error: PageError;
};

/** The committed page: what the screen shows and what the public page state describes. */
export type Frame = Pick<
	PreparedPage,
	| "historyState"
	| "entries"
	| "error"
	| "head"
	| "documentAttrs"
	| "stylesheets"
	| "preparedAt"
	| "readSequence"
	| "records"
	| "serverFailure"
> & {
	/** Advances with each frame, so that a late render failure can be matched to the frame that failed. */
	readonly revision: number;
	readonly href: string;
	/** The history entry's key; undefined when the entry predates the client. */
	readonly entryKey: string | undefined;
	/** The history entry's position; undefined when Vorma did not write the entry. */
	readonly entryPosition: HistoryPosition | undefined;
	/** The history entry's index in the Navigation API's entries; undefined where the browser has no Navigation API. */
	readonly entryNavigationIndex: number | undefined;
	readonly commitReason: CommitReason;
	/** Explicitly declared client-only search parameter shapes active on this frame. */
	readonly clientOnlySearchShapes: ReadonlyArray<SearchObjectShape>;
	/**
	 * The scroll that the renderer applies once, when the destination exists in
	 * the DOM; `ClientCtx.scrollApplication` records whether it was applied.
	 * For a frame that a navigation committed, the renderer resets focus with
	 * it (`markFrameCommitted`).
	 */
	readonly scrollIntent: ScrollTarget | undefined;
};

/** The engine keeps the prepared read's identity when it commits the page. */
export type CommittedFrame = Frame & PreparedPage;

/** The internal state record stored in `coreStateAtom`. Public atoms derive from it. */
export type CoreSlices = {
	readonly nav: PendingNav | undefined;
	readonly lastNavResult: Exit.Exit<NavResult, NavError> | undefined;
	readonly revalidation: RevalidationState;
	readonly prefetches: ReadonlyArray<{ readonly href: string }>;
	readonly apiEndpointCalls: ReadonlyArray<ActiveApiEndpointCall>;
	readonly workIndicatorVisible: boolean;
	readonly buildSkew: BuildSkew | undefined;
};

export type CoreState = CoreSlices &
	(
		| {
				readonly lifecycle: "pre-boot" | "booting";
				readonly frame: undefined;
		  }
		| {
				readonly lifecycle: "ready" | "boot-failed";
				readonly frame: CommittedFrame;
		  }
		| {
				readonly lifecycle: "disposed";
				readonly frame: CommittedFrame | undefined;
		  }
	);

export const INITIAL_CORE_STATE: CoreState = {
	lifecycle: "pre-boot",
	frame: undefined,
	nav: undefined,
	lastNavResult: undefined,
	revalidation: {
		phase: "idle",
		lastResult: Option.none(),
	},
	prefetches: [],
	apiEndpointCalls: [],
	workIndicatorVisible: false,
	buildSkew: undefined,
};
