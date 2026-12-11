/**
 * Internal protocol, wire, header, event, and limit constants shared across
 * `primitives-ts` modules and tests.
 */

/** Maximum safe 32-bit signed timer delay accepted by standard JS timers. */
export const MAX_TIMER_MILLIS = 2_147_483_647;

export const THEME_PREFERENCE_LIGHT = "light";

export const THEME_PREFERENCE_DARK = "dark";

export const THEME_PREFERENCE_SYSTEM = "system";

export const THEME_DARK_MEDIA_QUERY = "(prefers-color-scheme: dark)";

export const DOM_EVENT_CHANGE = "change";

export const DOM_EVENT_FOCUS = "focus";

export const DOM_EVENT_PAGESHOW = "pageshow";

export const DOM_EVENT_STORAGE = "storage";

export const DOM_EVENT_VISIBILITY_CHANGE = "visibilitychange";

export const MNEMONIC_CHECKSUM_DOMAIN = "mnemonic-codec/v1/checksum";

export const COOKIE_PREFIX_HOST = "__Host-";

export const COOKIE_PREFIX_DEV = "__Dev-";

export const COOKIE_PREFIX_SECURE = "__Secure-";

/** Maximum accepted serialized browser cookie length in UTF-16 code units. */
export const MAX_COOKIE_SIZE = 4096;

/** Maximum accepted individual cookie attribute value length per RFC 6265bis §5.6. */
export const MAX_COOKIE_ATTRIBUTE_VALUE_SIZE = 1024;

/** Maximum accepted Cookie header length in UTF-16 code units (exclusive upper bound). */
export const MAX_COOKIE_HEADER_SIZE = 16 * 1024;

export const COOKIE_ATTR_PATH = "Path";

export const COOKIE_ATTR_DOMAIN = "Domain";

export const COOKIE_ATTR_SAME_SITE = "SameSite";

export const COOKIE_ATTR_SECURE = "Secure";

export const COOKIE_ATTR_PARTITIONED = "Partitioned";

export const COOKIE_ATTR_MAX_AGE = "Max-Age";

export const COOKIE_SAME_SITE_NONE = "None";

export const COOKIE_SAME_SITE_LAX = "Lax";

export const COOKIE_SAME_SITE_STRICT = "Strict";

export const HTTP_METHOD_GET = "GET";

export const FETCH_CACHE_NO_STORE = "no-store";

export const HTTP_HEADER_ACCEPT = "accept";

export const HTTP_HEADER_CONTENT_TYPE = "content-type";

export const HTTP_HEADER_LAST_EVENT_ID = "last-event-id";

export const SSE_MEDIA_TYPE = "text/event-stream";

export const SSE_DEFAULT_EVENT_TYPE = "message";

export const SSE_FIELD_DATA = "data";

export const SSE_FIELD_EVENT = "event";

export const SSE_FIELD_ID = "id";

export const SSE_FIELD_RETRY = "retry";

/** Maximum character length accepted by `generateRandomTextId`. */
export const MAX_RANDOM_TEXT_LENGTH = 0x0fff_ffff;

/** Maximum word count accepted by `generateRandomWordId`. */
export const MAX_RANDOM_WORD_COUNT = Math.floor(MAX_RANDOM_TEXT_LENGTH / 9);
