/*
Canonical service, component, shared-atom, slot, mount, subscription, and child-key
names for `@vorma/client/effect-ui`.
*/

import { DOCUMENT_PROTOCOL } from "../protocol/contract.ts";

/** Service identifiers, component names, and runtime keys owned by `@vorma/client/effect-ui`. */
export const EFFECT_UI_CONTRACT = {
	serviceIds: {
		commands: {
			navigate: "@vorma/client/effect-ui/Navigate",
			go: "@vorma/client/effect-ui/Go",
			prefetch: "@vorma/client/effect-ui/Prefetch",
			revalidate: "@vorma/client/effect-ui/Revalidate",
			invalidateClientData:
				"@vorma/client/effect-ui/InvalidateClientData",
			callApiEndpoint: "@vorma/client/effect-ui/CallApiEndpoint",
		},
	},
	componentNames: {
		frameOutlet: "VormaFrameOutlet",
		positionOutlet: "VormaPositionOutlet",
		link: "VormaLink",
		testError: "VormaTestError",
	},
	sharedKeyNames: {
		adapterCtx: "VormaAdapterCtx",
		committedFrameRevision: "VormaCommittedFrameRevision",
		positionSlot: "VormaPositionSlot",
		clientState: "VormaClientState",
		pageState: "VormaPageState",
		navState: "VormaNavState",
		revalidationState: "VormaRevalidationState",
		workState: "VormaWorkState",
		workIndicatorActive: "VormaWorkIndicatorActive",
		buildSkew: "VormaBuildSkew",
		patternMatch: "VormaPatternMatch",
		linkState: "VormaLinkState",
		linkSnapshot: "VormaLinkSnapshot",
	},
	slotNames: {
		outlet: "outlet",
	},
	mountNames: {
		commitRevision: "VormaCommitRevision",
		linkInteraction: "VormaLinkInteraction",
	},
	commandNames: {
		reportRenderFailure: "VormaReportRenderFailure",
	},
	subscriptionNames: {
		clientState: "vorma-client-state",
		clientEvents: "vorma-client-events",
		urlSync: "vorma-url-sync",
	},
	keys: {
		positionOutletPrefix: "vorma-pos:",
		positionViewPrefix: "vorma-view:",
		positionErrorPrefix: "vorma-error:",
		positionFallbackErrorPrefix: "vorma-fallback-error:",
	},
	attrs: {
		outlet: "data-vorma-outlet",
		href: "href",
		target: "target",
		rel: "rel",
		ariaCurrent: DOCUMENT_PROTOCOL.attrs.ariaCurrent,
	},
	css: {
		displayProperty: "display",
		displayContentsValue: "contents",
		importantPriority: "important",
	},
} as const;
