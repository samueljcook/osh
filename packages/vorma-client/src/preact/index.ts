/**
 * `@vorma/client/preact` provides the Preact adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for Preact, and binding Preact component types. Import all renderer-neutral
 * Vorma utilities and types from `@vorma/client`.
 * Applications must declare `effect` 4 or later and Preact 11, and they must
 * use Preact's JSX runtime.
 */

import type * as Clock from "effect/Clock";
import {
	Component,
	createContext,
	createElement,
	type ComponentChildren,
	type ComponentType,
	type JSX,
} from "preact";
import {
	useCallback,
	useContext,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "preact/hooks";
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
import {
	createVdomAdapter,
	type VdomClientOptions,
	type VdomErrorComponent,
	type VdomRuntime,
} from "../engine/adapter-shared/vdom-adapter.js";
import type {
	NavTarget,
	ViewDeclaredErrorOf,
	ViewPattern,
} from "../engine/index.js";
import { useSyncExternalStore } from "./external-store.js";

export type { UseMutationOptions, UseUrlSyncOptions };

const preactVdomAdapter = createVdomAdapter({
	adapterName: "Preact",
	createElement: createElement as VdomRuntime["createElement"],
	Component: Component as unknown as VdomRuntime["Component"],
	createContext: createContext as unknown as VdomRuntime["createContext"],
	useContext: useContext as unknown as VdomRuntime["useContext"],
	useState,
	useEffect,
	useLayoutEffect,
	useRef,
	useMemo,
	useCallback,
	useSyncExternalStore,
});

export type DefaultLinkProps = Partial<
	LinkBehaviorProps & Omit<JSX.IntrinsicElements["a"], "href" | "children">
>;

type AnchorProps = LinkBehaviorProps &
	Omit<JSX.IntrinsicElements["a"], "href"> & {
		readonly children?: ComponentChildren;
	};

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
 * A Preact view definition read by `vorma-build` and `@vorma/client`.
 *
 * @vormaViewDef The build identifies view definitions through this declaration.
 */
export type ViewDef<Pattern extends ViewPattern, ClientOutput> = GenericViewDef<
	Pattern,
	ClientOutput,
	ComponentType<never>
>;

/** Creates an instance-first Vorma Preact client without `options.debounceRendering` patches. */
export function createVormaClient(options: VormaClientOptions): VormaClient {
	return preactVdomAdapter.createVormaClient({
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

export const Link = preactVdomAdapter.Link as (props: LinkProps) => JSX.Element;
export const useClientState = preactVdomAdapter.useClientState;
export const useVormaClient = preactVdomAdapter.useVormaClient;
export const useQuery = preactVdomAdapter.useQuery;
export const useMutation = preactVdomAdapter.useMutation;
export const useUrlSync = preactVdomAdapter.useUrlSync;

export type {} from "../index.js";
