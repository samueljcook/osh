import * as Result from "effect/Result";
import { resolveRedirectUrl } from "primitives-ts/http/redirects";
import type { RawTarget } from "../protocol/generated-types.ts";
import { buildHref } from "../protocol/href.ts";

/** Fallback base URL used when resolving relative targets outside a browser document (for example, in Node unit tests). */
export const DEFAULT_BASE_HREF = "http://localhost/";

/** Returns the active document URL in a browser, or `DEFAULT_BASE_HREF` when `window` is unavailable. */
export function readDocumentBaseHref(): string {
	return typeof window !== "undefined"
		? window.location.href
		: DEFAULT_BASE_HREF;
}

/** Whether a link target URL uses an allowed scheme (`http:`, `https:`, `mailto:`, or `tel:`). */
export function checkAllowedLinkProtocol(url: URL): boolean {
	return (
		url.protocol === "http:" ||
		url.protocol === "https:" ||
		url.protocol === "mailto:" ||
		url.protocol === "tel:"
	);
}

/** Whether a navigation URL uses an allowed HTTP(S) scheme (`http:` or `https:`). */
export function checkAllowedNavProtocol(url: URL): boolean {
	return url.protocol === "http:" || url.protocol === "https:";
}

/**
 * Turns a target into a validated href, or an error message. A raw href must
 * parse as a URL and use an allowed link scheme (`http:`, `https:`, `mailto:`,
 * or `tel:`).
 */
export function resolveTargetHref(
	target: RawTarget,
): Result.Result<string, string> {
	if (target.href !== undefined) {
		const url = Result.try(
			() => new URL(target.href, readDocumentBaseHref()),
		);
		if (Result.isFailure(url)) {
			return Result.fail("a target href must be a valid URL");
		}
		if (!checkAllowedLinkProtocol(url.success)) {
			return Result.fail(
				`a target does not accept a ${url.success.protocol} URL`,
			);
		}
		return Result.succeed(target.href);
	}
	if (typeof target.pattern !== "string") {
		return Result.fail("a target needs an href or a pattern");
	}
	const built = buildHref({
		kind: "view",
		pattern: target.pattern,
		params: target.params,
		splatValues: target.splatValues,
		search: { kind: "input", input: target.input },
		hash: target.hash,
	});
	return Result.isSuccess(built)
		? Result.succeed(built.success)
		: Result.fail(built.failure.msg);
}

/** Whether `navigate` handles the URL in this document: HTTP or HTTPS on the document's origin. */
export function checkNavigableOrigin(url: URL): boolean {
	const origin = new URL(readDocumentBaseHref()).origin;
	return (
		(url.protocol === "http:" || url.protocol === "https:") &&
		url.origin === origin
	);
}

/** Whether the client, not the browser, navigates to the href: it parses, and it is navigable. */
export function checkNavigableHref(href: string | undefined): boolean {
	const base = readDocumentBaseHref();
	return (
		href !== undefined &&
		URL.canParse(href, base) &&
		checkNavigableOrigin(new URL(href, base))
	);
}

/** The path and search that identify a destination; hashes do not. */
export function readDestination(url: URL): string {
	return `${url.pathname}${url.search}`;
}

/**
 * Resolves a redirect `Location` value against `baseUrl` (preserving any
 * fragment from `fragmentSourceHref` when the base URL has none) and rejects
 * non-HTTP(S) schemes.
 */
export function resolveHttpRedirectUrl(input: {
	readonly location: string;
	readonly baseUrl: URL | string;
	readonly fragmentSourceHref?: string | undefined;
}): Result.Result<URL, unknown> {
	const requestUrl = Result.try(() => {
		const parsed = new URL(
			typeof input.baseUrl === "string"
				? input.baseUrl
				: input.baseUrl.href,
		);
		if (
			input.fragmentSourceHref !== undefined &&
			!parsed.href.includes("#")
		) {
			const fragmentStart = input.fragmentSourceHref.indexOf("#");
			if (fragmentStart !== -1) {
				parsed.hash = input.fragmentSourceHref.slice(fragmentStart);
			}
		}
		return parsed;
	});
	if (Result.isFailure(requestUrl)) {
		return Result.fail(requestUrl.failure);
	}
	const target = resolveRedirectUrl({
		location: input.location,
		requestUrl: requestUrl.success,
	});
	if (Result.isFailure(target)) {
		return Result.fail(target.failure.cause);
	}
	if (
		target.success.protocol !== "http:" &&
		target.success.protocol !== "https:"
	) {
		return Result.fail(
			new Error(
				`A redirect named a non-HTTP target: ${target.success.href}`,
			),
		);
	}
	return Result.succeed(target.success);
}
