/**
 * `@vorma/client/react` provides the React adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for React through `@effect/atom-react`, and binding React component types.
 * Import all renderer-neutral Vorma utilities and types from `@vorma/client`.
 * Applications must declare `effect` 4.2 or later, `@effect/atom-react` 4.2 or
 * later, `react` 19 or later, and the matching React types.
 */

import type { ComponentType } from "react";
import {
	brandRendererNeutralView,
	type ChildErrorProps,
	type ClientLoaderFn,
	type ViewDef as GenericViewDef,
	type ViewOptions as GenericViewOptions,
	type ViewProps as GenericViewProps,
} from "../adapter/index.ts";
import type { ViewPattern } from "../engine/public-client.ts";
import {
	useLinkState,
	useUrlSync,
	useVormaClient,
	type UseUrlSyncOptions,
} from "./hooks.ts";
import { Link, type LinkProps } from "./link.tsx";
import {
	createVormaClient,
	type DefaultLinkProps,
	type VormaClientOptions,
} from "./runtime.tsx";

export { Link, createVormaClient, useLinkState, useUrlSync, useVormaClient };

export type {
	DefaultLinkProps,
	LinkProps,
	UseUrlSyncOptions,
	VormaClientOptions,
};

/** Props passed to a React route view component for `Pattern` and its `ClientOutput`. */
export type ViewProps<
	Pattern extends ViewPattern,
	ClientOutput,
> = GenericViewProps<Pattern, ClientOutput, ComponentType>;

/** Options accepted by `@vorma/client/react`'s `createView`. */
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

/** Defines the view for one route pattern. */
export function createView<const Pattern extends ViewPattern, ClientOutput>(
	def: ViewOptions<Pattern> & {
		readonly clientLoader: ClientLoaderFn<Pattern, ClientOutput>;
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

export type {} from "../index.ts";
