/**
 * `@vorma/client/solid` provides the Solid adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for Solid, and binding Solid component types. Import all renderer-neutral
 * Vorma functions from `@vorma/client`.
 * Applications must declare matching Solid 2 versions of `solid-js` and `@solidjs/web`.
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
