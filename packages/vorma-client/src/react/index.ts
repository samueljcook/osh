/**
 * `@vorma/client/react` provides the React adapter: mounting the root outlet,
 * rendering views, error components, and links, exposing reactive client state
 * for React, and binding React component types. Import all renderer-neutral
 * Vorma functions from `@vorma/client`.
 * Applications must declare `react` and `react-dom` 18 or later and the matching React types.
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
