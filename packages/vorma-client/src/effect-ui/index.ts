/**
 * `@vorma/client/effect-ui` provides the Effect UI adapter: mounting the root
 * outlet without Effect UI's router, nesting routes through `slots: ["outlet"]`,
 * sharing reactive Vorma state through `UiAtom`, providing headless `parts`
 * `Link`, and exposing Effect-native Commands and Subscriptions. Import all
 * renderer-neutral Vorma utilities and types from `@vorma/client`.
 * Applications must declare `effect` 4.2 or later.
 */

import { brandRendererNeutralView } from "../adapter/index.ts";
import type {
	ChildErrorProps,
	ClientLoaderFn,
	NotFoundClientLoaderFn,
} from "../adapter/index.ts";
import type { ViewPattern } from "../engine/public-client.ts";
import { PATTERN_PROTOCOL } from "../protocol/contract.ts";
import {
	VormaCallApiEndpoint,
	VormaCommandsLayer,
	VormaGo,
	VormaInvalidateClientData,
	VormaNavigate,
	VormaPrefetch,
	VormaRevalidate,
	backCommand,
	callApiEndpointCommand,
	forwardCommand,
	goCommand,
	invalidateClientDataCommand,
	navigateCommand,
	prefetchCommand,
	revalidateCommand,
} from "./commands.ts";
import type { VormaCommandServices } from "./commands.ts";
import { Link } from "./link.ts";
import { createVormaClient } from "./runtime.ts";
import type { VormaClientOptions, VormaProvidedServices } from "./runtime.ts";
import {
	childErrorPropsSchema,
	defaultErrorPropsSchema,
	notFoundViewPropsSchema,
	viewPropsSchema,
} from "./schemas.ts";
import type {
	DefaultErrorProps,
	DefaultLinkProps,
	EffectUiErrorComponent,
	EffectUiViewComponent,
	LinkDefaultHtmlProps,
	LinkProps,
	NotFoundViewDef,
	NotFoundViewOptions,
	NotFoundViewProps,
	OutletSlotName,
	ViewDef,
	ViewOptions,
	ViewProps,
} from "./schemas.ts";
import {
	VormaBuildSkew,
	VormaClientState,
	VormaLinkState,
	VormaNavState,
	VormaPageState,
	VormaPatternMatch,
	VormaRevalidationState,
	VormaWorkIndicatorActive,
	VormaWorkState,
} from "./services.ts";
import type { LinkStateSelection } from "./services.ts";
import {
	clientEventsSubscription,
	clientStateSubscription,
	urlSyncSubscription,
} from "./subscriptions.ts";
import type { UrlSyncSubscriptionOptions } from "./subscriptions.ts";

export {
	Link,
	VormaBuildSkew,
	VormaCallApiEndpoint,
	VormaClientState,
	VormaCommandsLayer,
	VormaGo,
	VormaInvalidateClientData,
	VormaLinkState,
	VormaNavState,
	VormaNavigate,
	VormaPageState,
	VormaPatternMatch,
	VormaPrefetch,
	VormaRevalidate,
	VormaRevalidationState,
	VormaWorkIndicatorActive,
	VormaWorkState,
	backCommand,
	callApiEndpointCommand,
	childErrorPropsSchema,
	clientEventsSubscription,
	clientStateSubscription,
	createVormaClient,
	defaultErrorPropsSchema,
	forwardCommand,
	goCommand,
	invalidateClientDataCommand,
	navigateCommand,
	notFoundViewPropsSchema,
	prefetchCommand,
	revalidateCommand,
	urlSyncSubscription,
	viewPropsSchema,
};

export type {
	ChildErrorProps,
	DefaultErrorProps,
	DefaultLinkProps,
	EffectUiErrorComponent,
	EffectUiViewComponent,
	LinkDefaultHtmlProps,
	LinkProps,
	LinkStateSelection,
	NotFoundViewDef,
	NotFoundViewOptions,
	NotFoundViewProps,
	OutletSlotName,
	UrlSyncSubscriptionOptions,
	ViewDef,
	ViewOptions,
	ViewProps,
	VormaClientOptions,
	VormaCommandServices,
	VormaProvidedServices,
};

/**
 * Defines the Effect UI view for one route pattern.
 *
 * Pair this with `viewPropsSchema(pattern, clientLoader)` on the component so
 * that generated types shape `props.serverOutput` and `props.clientOutput`
 * automatically from the Rust route declaration: ready values on default
 * `"blocking"` routes, `LayerDataState` (`pending`, `ready` with
 * `revalidating`, or `error` with `retryFn`) on `.immediate()` routes, and
 * `undefined` on client-only routes or views without a `clientLoader`. Every
 * mounted view also receives `props.scope` and `props.retainResource`. Use
 * `staleTimeMillis` and `retainTimeMillis` to control fresh reuse and
 * immediate-route stale-while-revalidate retention.
 */
export function createView<const Pattern extends ViewPattern, ClientOutput>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader: ClientLoaderFn<Pattern, ClientOutput>;
		readonly component?: EffectUiViewComponent<
			ViewProps<Pattern, ClientOutput, true>
		>;
	},
): ViewDef<Pattern, ClientOutput>;
export function createView<const Pattern extends ViewPattern>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader?: never;
		readonly component?: EffectUiViewComponent<
			ViewProps<Pattern, undefined, false>
		>;
	},
): ViewDef<Pattern, undefined>;
export function createView(def: object): object {
	return brandRendererNeutralView(def);
}

/** Defines the dedicated in-layout Effect UI not-found view. */
export function createNotFoundView<ClientOutput>(
	def: NotFoundViewOptions & {
		readonly clientLoader: NotFoundClientLoaderFn<ClientOutput>;
		readonly component?: EffectUiViewComponent<
			NotFoundViewProps<ClientOutput>
		>;
	},
): NotFoundViewDef<ClientOutput>;
export function createNotFoundView(
	def: NotFoundViewOptions & {
		readonly clientLoader?: never;
		readonly component?: EffectUiViewComponent<
			NotFoundViewProps<undefined>
		>;
	},
): NotFoundViewDef<undefined>;
export function createNotFoundView(def: object): object {
	return brandRendererNeutralView({
		...def,
		pattern: PATTERN_PROTOCOL.notFoundPattern,
	});
}

export type {} from "../index.ts";
