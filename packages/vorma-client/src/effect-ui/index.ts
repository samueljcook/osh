/**
 * `@vorma/client/effect-ui` provides the Effect UI adapter: mounting the root
 * outlet without Effect UI's router, nesting routes through `slots: ["outlet"]`,
 * sharing reactive Vorma state through `UiAtom`, providing headless `parts`
 * `Link`, and exposing Effect-native Commands and Subscriptions. Import all
 * renderer-neutral Vorma utilities and types from `@vorma/client`.
 * Applications must declare `effect` 4.2 or later.
 */

import {
	brandRendererNeutralView,
	type ChildErrorProps,
	type ClientLoaderFn,
} from "../adapter/index.ts";
import type { ViewPattern } from "../engine/public-client.ts";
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
	type VormaCommandServices,
} from "./commands.ts";
import { Link } from "./link.ts";
import {
	createVormaClient,
	type VormaClientOptions,
	type VormaProvidedServices,
} from "./runtime.ts";
import {
	childErrorPropsSchema,
	defaultErrorPropsSchema,
	viewPropsSchema,
	type DefaultErrorProps,
	type DefaultLinkProps,
	type EffectUiErrorComponent,
	type EffectUiViewComponent,
	type LinkDefaultHtmlProps,
	type LinkProps,
	type OutletSlotName,
	type ViewDef,
	type ViewOptions,
	type ViewProps,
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
	type LinkStateSelection,
} from "./services.ts";
import {
	clientEventsSubscription,
	clientStateSubscription,
	urlSyncSubscription,
	type UrlSyncSubscriptionOptions,
} from "./subscriptions.ts";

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
	OutletSlotName,
	UrlSyncSubscriptionOptions,
	ViewDef,
	ViewOptions,
	ViewProps,
	VormaClientOptions,
	VormaCommandServices,
	VormaProvidedServices,
};

/** Defines the Effect UI view for one route pattern. */
export function createView<const Pattern extends ViewPattern, ClientOutput>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader: ClientLoaderFn<Pattern, ClientOutput>;
		readonly component?: EffectUiViewComponent<
			ViewProps<Pattern, ClientOutput>
		>;
	},
): ViewDef<Pattern, ClientOutput>;
export function createView<const Pattern extends ViewPattern>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader?: never;
		readonly component?: EffectUiViewComponent<
			ViewProps<Pattern, undefined>
		>;
	},
): ViewDef<Pattern, undefined>;
export function createView(def: object): object {
	return brandRendererNeutralView(def);
}

export type {} from "../index.ts";
