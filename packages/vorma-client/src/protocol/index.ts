/**
 * Shared Vorma wire protocol vocabulary and route pattern encoding. This entry
 * uses only lightweight `effect/Result` values and does not depend on the
 * Effect fiber runtime or a DOM environment.
 */

export {
	ASSET_PROTOCOL,
	DEV_CONTROLS_PROTOCOL,
	DOCUMENT_PROTOCOL,
	GENERATED_TYPES_PROTOCOL,
	HTTP_PROTOCOL,
	PACKAGE_SPECIFIERS,
	PATTERN_PROTOCOL,
	SEARCH_WIRE_PROTOCOL,
} from "./contract.ts";
export {
	encodeRoutePattern,
	formatPathWireError,
	type PathWireError,
} from "./path.ts";
