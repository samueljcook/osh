/**
 * `@vorma/client/preact` provides the Preact adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for Preact, and binding Preact component types. Import all renderer-neutral
 * Vorma functions from `@vorma/client`.
 * Applications must declare Preact 11 and use its JSX runtime.
 */

export {
	createVormaClient,
	useMutation,
	useQuery,
	useUrlSync,
	Link,
	useClientState,
	createView,
} from "./adapter.js";
export type {
	VormaClientOptions,
	UseMutationOptions,
	UseUrlSyncOptions,
	DefaultLinkProps,
	LinkProps,
	ViewDef,
	ViewOptions,
	ViewProps,
} from "./adapter.js";

export type {} from "../index.js";
