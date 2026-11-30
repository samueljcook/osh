/** @jsxImportSource preact */

/**
 * `@vorma/client/preact`: the Preact adapter. It mounts the root outlet and renders
 * views, error components, and links; it makes the core's state reactive in
 * Preact's form; and it passes Preact's component type through the types. Every
 * other Vorma function comes from `@vorma/client`.
 */

export { createVormaClient } from "./application.js";
export type { VormaClientOptions } from "./application.js";
export { useMutation, useQuery, useUrlSync } from "./hooks.js";
export type { UseMutationOptions, UseUrlSyncOptions } from "./hooks.js";
export { Link } from "./link.js";
export type { DefaultLinkProps, LinkProps } from "./link.js";
export { useClientState } from "./client-state.js";
export { createView } from "./view.js";
export type { ViewDef, ViewOptions, ViewProps } from "./view.js";
