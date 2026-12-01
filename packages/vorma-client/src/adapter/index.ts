/**
 * Public, instance-first renderer adapter interface (`@vorma/client/adapter`).
 * React, Preact, and custom browser renderers use this contract to mount a root
 * element and report when they have rendered a frame.
 * Applications and custom adapters that import this entry must declare `effect`
 * 4 or later.
 */

export {
	brandRendererNeutralView,
	checkNavigableHref,
	checkRendererNeutralView,
	computeLinkState,
	computeLinkStateWithCurrentPage,
	createClientWithAdapter,
	createLinkIntent,
	resolveTargetHref,
	selectLinkStateFacts,
	toBrowserPageError,
	type Frame,
	type FrameError,
	type LinkIntent,
	type LinkStateFacts,
	type RendererAdapter,
	type RouteEntry,
	type VormaAdapterHost,
} from "../engine/adapter-api.js";
export {
	getDestinationDepth,
	selectErrorComponents,
} from "../engine/adapter-shared/outlet.js";
export type {
	BeforeLeaveCtx,
	BeforeLeaveFn,
	BeforePageCommitCtx,
	BeforePageCommitFn,
	ChildErrorProps,
	ClientLoaderCtx,
	ClientOutputScope,
	RendererNeutralViewDef,
	RendererNeutralViewProps,
	ViewDef,
	ViewOptions,
	ViewProps,
} from "../protocol/views.js";
export type {
	BootResult,
	ClientState,
	ClientStateChange,
	CoreOptions,
	NavOptions,
	NavResult,
	PageError,
	PrefetchResult,
	UrlSync,
	UrlSyncOptions,
	VormaClient,
	WatchedQuery,
	WatchedQueryState,
	WatchQueryOptions,
} from "../protocol/results.js";
