/**
 * Public renderer adapter interface (`@vorma/client/adapter`).
 * React, Effect UI, and custom browser renderers use this contract to mount a
 * root element and report when they have rendered a frame.
 * Applications and custom adapters that import this entry must declare `effect`
 * 4.2 or later.
 */

export {
	brandRendererNeutralView,
	checkNavigableHref,
	checkRendererNeutralView,
	committedFrameAtom,
	computeLinkState,
	computeLinkStateWithCurrentPage,
	createClientDefinitionWithAdapter,
	encodeLinkAtomKey,
	linkSnapshotAtomFamily,
	projectAdapterFrame,
	reportUnhandledNavError,
	resolveTargetHref,
	selectErrorComponents,
	selectLinkStateFacts,
	toBrowserPageError,
	type AdapterDefinitionOptions,
	type Frame,
	type FrameError,
	type LinkAtomSnapshot,
	type LinkIntent,
	type LinkStateFacts,
	type RendererAdapter,
	type RouteEntry,
	type VormaAdapterHost,
} from "../engine/adapter-api.ts";
export type {
	BeforeLeaveCtx,
	BeforeLeaveFn,
	BeforePageCommitCtx,
	BeforePageCommitFn,
	ChildErrorProps,
	ClientLoaderCtx,
	ClientLoaderFn,
	NotFoundClientLoaderCtx,
	NotFoundClientLoaderFn,
	NotFoundViewDef,
	NotFoundViewOptions,
	NotFoundViewProps,
	RendererNeutralViewDef,
	RendererNeutralViewProps,
	ViewDef,
	ViewOptions,
	ViewProps,
} from "../engine/views.ts";
export type {
	ClientState,
	CoreOptions,
	NavOptions,
	NavResult,
	PageError,
	PrefetchResult,
	SyncUrlOptions,
	VormaClientDefinition,
	VormaClientService,
} from "../engine/types.ts";
