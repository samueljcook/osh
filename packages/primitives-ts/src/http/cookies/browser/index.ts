import * as Result from "effect/Result";
import {
	COOKIE_ATTR_DOMAIN,
	COOKIE_ATTR_MAX_AGE,
	COOKIE_ATTR_PARTITIONED,
	COOKIE_ATTR_PATH,
	COOKIE_ATTR_SAME_SITE,
	COOKIE_ATTR_SECURE,
	COOKIE_PREFIX_DEV,
	COOKIE_PREFIX_HOST,
	COOKIE_SAME_SITE_LAX,
	COOKIE_SAME_SITE_NONE,
	COOKIE_SAME_SITE_STRICT,
	MAX_COOKIE_ATTRIBUTE_VALUE_SIZE,
	MAX_COOKIE_SIZE,
} from "../../../contract.ts";
import { encodeUtf8 } from "../../../encoding/utf8/index.ts";
import type { CookieError } from "../headers/index.ts";
import { parseCookieValue } from "../headers/index.ts";
import { testUnprefixedCookieName, COOKIE_VALUE_PATTERN } from "../syntax.ts";

/** Browser scope, with either a managed host prefix or explicit path/domain. */
export type CookieScope =
	/** Managed host-only scope (`__Host-` over HTTPS or `__Dev-` over loopback HTTP, `Path=/`, no `Domain`). */
	| { readonly kind: "host-only" }
	/** Caller-supplied path and optional domain scope using the unprefixed cookie name. */
	| {
			readonly kind: "explicit";
			/** Path attribute written to the cookie. */
			readonly path: string;
			/** Optional Domain attribute written to the cookie, or `undefined` to omit `Domain`. */
			readonly domain: string | undefined;
	  };

/** Explicit browser policy. Browser-created cookies cannot be HttpOnly. */
export type BrowserCookieOptions = {
	/** Unprefixed cookie name before any managed scope prefix is prepended. */
	readonly name: string;
	/** Host-only or explicit path and domain scope for the cookie. */
	readonly scope: CookieScope;
	/**
	 * `https` writes Secure and uses `__Host-` for host-only scope.
	 * `loopback-http` adapts the attributes for local development over loopback
	 * HTTP: it writes neither Secure nor Partitioned, uses `__Dev-` for host-only
	 * scope, and rejects `sameSite: "none"`.
	 */
	readonly security: "https" | "loopback-http";
	/** `SameSite` policy attribute written to the cookie (`lax`, `strict`, or `none`). */
	readonly sameSite: "lax" | "strict" | "none";
	/**
	 * Writes Partitioned under `https`. Under `loopback-http`, the writer omits
	 * Partitioned even when this value is true.
	 */
	readonly partitioned: boolean;
	/** Undefined selects a browser-session cookie; supplied lifetimes must be positive integers. */
	readonly maxAgeSeconds: number | undefined;
	/** Percent encoding supports arbitrary Unicode text; raw values use cookie syntax directly. */
	readonly encoding: "raw" | "percent";
};

const cookieDefinitionBrand: unique symbol = Symbol(
	"browser-cookie-definition",
);

/** Immutable creation/deletion scope. Construct it with defineBrowserCookie. */
export type BrowserCookieDefinition = {
	readonly [cookieDefinitionBrand]: true;
	/** Final resolved cookie name, including any managed `__Host-` or `__Dev-` prefix. */
	readonly name: string;
	/** Value encoding mode (`raw` or `percent`) used when reading and writing the cookie. */
	readonly encoding: "raw" | "percent";
	/** Pre-serialized static cookie attribute suffix appended when writing or deleting the cookie. */
	readonly attrs: string;
	/** Configured lifetime in seconds, or `undefined` for a browser-session cookie. */
	readonly maxAgeSeconds: number | undefined;
};

const COOKIE_ATTRIBUTE_PATTERN = /^[\x20-\x3a\x3c-\x7e]*$/;

function checkIpv4Address(domain: string): boolean {
	const parts = domain.split(".");
	if (parts.length !== 4) {
		return false;
	}
	return parts.every((part) => {
		if (!/^(?:0|[1-9]\d{0,2})$/.test(part)) {
			return false;
		}
		const value = Number(part);
		return value >= 0 && value <= 255;
	});
}

/**
 * Parses browser cookie policy and resolves its final name and scope.
 * Host-only scope uses __Host- over HTTPS and __Dev- over loopback HTTP, with
 * Path=/ and no Domain. Explicit scope retains the supplied unprefixed name.
 * Loopback HTTP disables Secure and Partitioned for either scope; applications
 * must use that transport mode only for local development. A name that starts
 * with `__Host-`, `__Dev-`, or `__Secure-` in any ASCII case is invalid.
 * Definition construction does not access document or write a cookie.
 */
export function defineBrowserCookie(
	options: BrowserCookieOptions,
): Result.Result<BrowserCookieDefinition, CookieError> {
	if (!testUnprefixedCookieName(options.name)) {
		return Result.fail({ kind: "invalid-name" });
	}
	const secure = options.security === "https";
	if (!secure && options.sameSite === "none") {
		return Result.fail({ kind: "same-site-requires-secure" });
	}
	if (
		options.maxAgeSeconds !== undefined &&
		(!Number.isSafeInteger(options.maxAgeSeconds) ||
			options.maxAgeSeconds <= 0)
	) {
		return Result.fail({ kind: "invalid-max-age" });
	}
	let name = options.name;
	let path = "/";
	let domain: string | undefined;
	if (options.scope.kind === "host-only") {
		name = `${secure ? COOKIE_PREFIX_HOST : COOKIE_PREFIX_DEV}${name}`;
	} else {
		path = options.scope.path;
		if (
			!path.startsWith("/") ||
			path.length > MAX_COOKIE_ATTRIBUTE_VALUE_SIZE ||
			!COOKIE_ATTRIBUTE_PATTERN.test(path)
		) {
			return Result.fail({ kind: "invalid-path" });
		}
		domain = options.scope.domain?.replace(/^\./, "").toLowerCase();
		const domainLabels = domain?.split(".");
		const lastLabel = domainLabels?.at(-1);
		if (
			domain !== undefined &&
			(domain.length === 0 ||
				domain.length > 253 ||
				checkIpv4Address(domain) ||
				(lastLabel !== undefined &&
					(/^[0-9]+$/.test(lastLabel) ||
						/^0x[0-9a-f]*$/.test(lastLabel))) ||
				(domainLabels ?? []).some((label) => {
					return (
						label.length === 0 ||
						label.length > 63 ||
						!/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label)
					);
				}))
		) {
			return Result.fail({ kind: "invalid-domain" });
		}
	}
	const sameSite =
		options.sameSite === "none"
			? COOKIE_SAME_SITE_NONE
			: options.sameSite === "lax"
				? COOKIE_SAME_SITE_LAX
				: COOKIE_SAME_SITE_STRICT;
	const attrs = `; ${COOKIE_ATTR_PATH}=${path}${domain === undefined ? "" : `; ${COOKIE_ATTR_DOMAIN}=${domain}`}; ${COOKIE_ATTR_SAME_SITE}=${sameSite}${secure ? `; ${COOKIE_ATTR_SECURE}` : ""}${secure && options.partitioned ? `; ${COOKIE_ATTR_PARTITIONED}` : ""}`;
	const definition: BrowserCookieDefinition = Object.freeze({
		[cookieDefinitionBrand]: true as const,
		name,
		encoding: options.encoding,
		attrs,
		maxAgeSeconds: options.maxAgeSeconds,
	});
	if (
		serializeCookie(definition, "", false).length > MAX_COOKIE_SIZE ||
		serializeCookie(definition, "", true).length > MAX_COOKIE_SIZE
	) {
		return Result.fail({ kind: "cookie-too-large" });
	}
	return Result.succeed(definition);
}

/** Reads a unique value from document.cookie using the selected encoding. */
export function getCookieValue(options: {
	readonly name: string;
	readonly encoding: "raw" | "percent";
}): Result.Result<string | undefined, CookieError> {
	const text = Result.try({
		try: () => document.cookie,
		catch: (): CookieError => {
			return { kind: "cookie-access-denied" };
		},
	});
	return Result.flatMap(text, (value) => parseCookieValue(value, options));
}

/**
 * Writes one cookie using its validated scope and selected value encoding.
 * Success reports an accepted document.cookie assignment; browser storage
 * policy can still reject the cookie without reporting an error.
 */
export function setCookieValue(
	definition: BrowserCookieDefinition,
	value: string,
): Result.Result<void, CookieError> {
	const encoded =
		definition.encoding === "raw"
			? Result.succeed(value)
			: encodePercentText(value);
	if (Result.isFailure(encoded)) {
		return Result.fail(encoded.failure);
	}
	if (!COOKIE_VALUE_PATTERN.test(encoded.success)) {
		return Result.fail({ kind: "invalid-value" });
	}
	return writeCookie(serializeCookie(definition, encoded.success, false));
}

/** Writes Max-Age=0 using the definition's exact name, path, domain, and partition policy. */
export function deleteCookie(
	definition: BrowserCookieDefinition,
): Result.Result<void, CookieError> {
	return writeCookie(serializeCookie(definition, "", true));
}

function serializeCookie(
	definition: BrowserCookieDefinition,
	value: string,
	remove: boolean,
): string {
	const maxAge = remove ? 0 : definition.maxAgeSeconds;
	return `${definition.name}=${value}${definition.attrs}${maxAge === undefined ? "" : `; ${COOKIE_ATTR_MAX_AGE}=${maxAge}`}`;
}
function writeCookie(text: string): Result.Result<void, CookieError> {
	if (text.length > MAX_COOKIE_SIZE) {
		return Result.fail({ kind: "cookie-too-large" });
	}
	return Result.try({
		try: () => {
			document.cookie = text;
		},
		catch: (): CookieError => {
			return { kind: "cookie-access-denied" };
		},
	});
}
function encodePercentText(text: string): Result.Result<string, CookieError> {
	if (text.length > MAX_COOKIE_SIZE) {
		return Result.fail({ kind: "cookie-too-large" });
	}
	const bytes = encodeUtf8(text, { invalidText: "reject" });
	if (Result.isFailure(bytes)) {
		return Result.fail({ kind: "invalid-utf8" });
	}
	let encoded = "";
	for (const byte of bytes.success) {
		const character = String.fromCharCode(byte);
		encoded += /^[A-Za-z0-9\-_.!~*'()]$/.test(character)
			? character
			: `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
		if (encoded.length > MAX_COOKIE_SIZE) {
			return Result.fail({ kind: "cookie-too-large" });
		}
	}
	return Result.succeed(encoded);
}
