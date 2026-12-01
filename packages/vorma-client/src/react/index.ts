/**
 * `@vorma/client/react` provides the React adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for React, and binding React component types. Import all renderer-neutral
 * Vorma utilities and types from `@vorma/client`.
 * Applications must declare `effect` 4 or later, `react` 18 or later, and the
 * matching React types.
 */

import type * as Clock from "effect/Clock";
import type {
	ComponentProps,
	ComponentType,
	ReactElement,
	ReactNode,
} from "react";
import {
	brandRendererNeutralView,
	type ChildErrorProps,
	type ClientLoaderCtx,
	type CoreOptions,
	type PageError,
	type ViewDef as GenericViewDef,
	type ViewOptions as GenericViewOptions,
	type ViewProps as GenericViewProps,
	type VormaClient,
} from "../adapter/index.js";
import type {
	UseMutationOptions,
	UseUrlSyncOptions,
} from "../engine/adapter-shared/hooks.js";
import type { LinkBehaviorProps } from "../engine/adapter-shared/link.js";
import type {
	VdomClientOptions,
	VdomErrorComponent,
} from "../engine/adapter-shared/vdom-adapter.js";
import type {
	NavTarget,
	ViewDeclaredErrorOf,
	ViewPattern,
} from "../engine/index.js";
import { reactVdomAdapter } from "./runtime.js";

export type { UseMutationOptions, UseUrlSyncOptions };

export type DefaultLinkProps = Partial<
	LinkBehaviorProps & Omit<ComponentProps<"a">, "href" | "children">
>;

type AnchorProps = LinkBehaviorProps &
	Omit<ComponentProps<"a">, "href"> & { readonly children?: ReactNode };

export type LinkProps = NavTarget & AnchorProps;

export type VormaClientOptions = CoreOptions & {
	/**
	 * Vorma calls this once after the first page commits to mount `RootOutlet`
	 * into `rootElement` and returns the unmount function called on disposal.
	 */
	readonly renderFn: (args: {
		readonly RootOutlet: ComponentType;
		readonly rootElement: HTMLElement;
	}) => () => void;
	/** Renders a failure when the parent view has no `childErrorComponent`, and renders a failed boot. */
	readonly defaultErrorComponent: ComponentType<{
		readonly error: PageError<ViewDeclaredErrorOf<ViewPattern>>;
	}>;
	/** Props that every `Link` starts from; a prop on the link wins. */
	readonly defaultLinkProps?: DefaultLinkProps;
	/** Optional Effect Clock for deterministic tests. */
	readonly clock?: Clock.Clock;
};

export type ViewProps<
	Pattern extends ViewPattern,
	ClientOutput,
> = GenericViewProps<Pattern, ClientOutput, ComponentType>;

export type ViewOptions<Pattern extends ViewPattern> = GenericViewOptions<
	Pattern,
	ComponentType<ChildErrorProps<Pattern>>
>;

/**
 * A React view definition read by `vorma-build` and `@vorma/client`.
 *
 * @vormaViewDef The build identifies view definitions through this declaration.
 */
export type ViewDef<Pattern extends ViewPattern, ClientOutput> = GenericViewDef<
	Pattern,
	ClientOutput,
	ComponentType<never>
>;

/** Creates an instance-first Vorma React client without `react-dom` `flushSync`. */
export function createVormaClient(options: VormaClientOptions): VormaClient {
	return reactVdomAdapter.createVormaClient({
		...options,
		renderFn: options.renderFn as VdomClientOptions["renderFn"],
		defaultErrorComponent:
			options.defaultErrorComponent as VdomErrorComponent,
		...(options.defaultLinkProps === undefined
			? {}
			: {
					defaultLinkProps: options.defaultLinkProps as Readonly<
						Record<string, unknown>
					>,
				}),
	});
}

/** Defines the view for one route pattern. */
export function createView<const Pattern extends ViewPattern, ClientOutput>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader: (
			ctx: ClientLoaderCtx<Pattern>,
		) => Promise<ClientOutput>;
		readonly component?: ComponentType<
			ViewProps<Pattern, NoInfer<ClientOutput>>
		>;
	},
): ViewDef<Pattern, ClientOutput>;
export function createView<const Pattern extends ViewPattern>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader?: never;
		readonly component?: ComponentType<ViewProps<Pattern, undefined>>;
	},
): ViewDef<Pattern, undefined>;
export function createView(def: object): object {
	return brandRendererNeutralView(def);
}

export const Link = reactVdomAdapter.Link as (props: LinkProps) => ReactElement;
export const useClientState = reactVdomAdapter.useClientState;
export const useVormaClient = reactVdomAdapter.useVormaClient;
export const useQuery = reactVdomAdapter.useQuery;
export const useMutation = reactVdomAdapter.useMutation;
export const useUrlSync = reactVdomAdapter.useUrlSync;

export type {} from "../index.js";
