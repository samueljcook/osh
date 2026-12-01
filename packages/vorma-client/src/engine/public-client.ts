import type { NavTarget, RawTarget } from "../protocol/generated-types.js";
import { resolveTargetHref } from "./targets.js";

export type {
	AnyApiEndpointCall,
	AnyPatternMatch,
	ApiEndpointContracts,
	ApiEndpointDeclaredErrorOf,
	ApiEndpointOutputOf,
	ApiEndpointRequestOptions,
	HrefTarget,
	MutationApiEndpointCall,
	NavTarget,
	OrUndefined,
	PageTarget,
	ParamName,
	PatternMatch,
	QueryApiEndpointCall,
	RejectUndeclaredOptions,
	StaticPublicAssetName,
	ViewChildDeclaredErrorOf,
	ViewClientOutputOf,
	ViewContracts,
	ViewDeclaredErrorOf,
	ViewInputOf,
	ViewPattern,
	ViewSearchOf,
	ViewServerLoaderPattern,
	ViewServerOutputOf,
	VormaGeneratedTypes,
} from "../protocol/generated-types.js";
export type {
	ApiEndpointCallId,
	ApiEndpointCallResult,
	BootResult,
	BuildSkew,
	ClientEvent,
	ClientState,
	ClientStateChange,
	CommitPageFn,
	CommitReason,
	CoreOptions,
	FailureSource,
	InvalidateClientDataOptions,
	MutationResult,
	NavOptions,
	NavResult,
	NavSource,
	PageError,
	PageState,
	PatternMatchSummary,
	PrefetchResult,
	PrepareRequestFn,
	RequestKind,
	RevalidateOnWindowFocusOptions,
	RevalidationFailureReason,
	RevalidationResult,
	UrlSync,
	UrlSyncOptions,
	VormaClient,
	WatchedQuery,
	WatchedQueryState,
	WatchQueryOptions,
	WorkIndicatorOptions,
} from "../protocol/results.js";
export type { RedirectStatus } from "../protocol/constants.js";
export type {
	BeforeLeaveCtx,
	BeforeLeaveFn,
	BeforePageCommitCtx,
	BeforePageCommitFn,
	ChildErrorProps,
	ClientLoaderCtx,
	ClientOutputScope,
	ViewDef,
	ViewOptions,
	ViewProps,
} from "../protocol/views.js";
export { CancelPageCommit } from "../protocol/views.js";
export type { LinkState, LinkStateRules } from "./link-state.js";
export { getLinkState, getPatternMatch } from "./link-state.js";

/**
 * Pure stateless href encoder for a navigation target. When deployment skew
 * protection is configured on a client instance, prefer `client.toHref(target)`
 * or pass `options.reservedDeploymentQueryParam`.
 */
export function toHref(
	target: NavTarget,
	options?: { readonly reservedDeploymentQueryParam?: string },
):
	| { readonly kind: "href"; readonly href: string }
	| { readonly kind: "invalid-target"; readonly msg: string } {
	const href = resolveTargetHref(
		target as RawTarget,
		options?.reservedDeploymentQueryParam,
	);
	return href.kind === "ok"
		? { kind: "href", href: href.value }
		: { kind: "invalid-target", msg: href.error };
}
