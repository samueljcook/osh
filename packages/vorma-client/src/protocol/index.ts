/**
 * Shared Vorma wire protocol vocabulary and route pattern encoding. This entry
 * does not depend on `effect` or a DOM environment.
 */

export {
	DEV_CONTROLS_PROTOCOL,
	DOCUMENT_PROTOCOL,
	GENERATED_TYPES_PROTOCOL,
	HTTP_PROTOCOL,
	PATTERN_PROTOCOL,
} from "./constants.js";
export {
	encodeRoutePattern,
	formatPathWireError,
	type PathWireError,
} from "./path.js";
