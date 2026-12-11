import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type { RedirectStatus } from "../protocol/contract.ts";
import { HTTP_PROTOCOL, PATTERN_PROTOCOL } from "../protocol/contract.ts";
import type { NavPayload } from "../protocol/wire.ts";
import { readNavPayload } from "../protocol/wire.ts";
import { getBootMetadata } from "./boot-metadata.ts";
import type { BootMetadata, ClientCtx } from "./ctx.ts";
import {
	readClientRedirect,
	readResponseText,
	sendPreparedRequest,
} from "./http-transport.ts";
import { readDestination } from "./targets.ts";
import type { BuildSkew, RequestKind } from "./types.ts";

export type PageRead =
	| { readonly kind: "payload"; readonly payload: NavPayload }
	/** Vorma's redirect of the read. */
	| {
			readonly kind: "redirect";
			readonly location: string;
			readonly baseUrl: URL;
			readonly status: RedirectStatus;
	  }
	| { readonly kind: "build-skew"; readonly skew: BuildSkew }
	/**
	 * The response is not Vorma's page payload: a redirect that Vorma did not
	 * make, a response without Vorma's build ID, or a response that is not
	 * successful and carries no JSON payload.
	 */
	| { readonly kind: "document" }
	| { readonly kind: "failure"; readonly cause: unknown };

const REQUEST_HEADERS = HTTP_PROTOCOL.requestHeaders;
const RESPONSE_HEADERS = HTTP_PROTOCOL.responseHeaders;
const QUERY_KEYS = HTTP_PROTOCOL.queryKeys;

/**
 * The query text of `search` without the pairs that name a key in `keys`, and
 * without a leading question mark. Every other pair keeps its spelling, so
 * that the server sees the query of a client read as it sees the query of a
 * document request for the same URL. A pair's key is decoded as the server
 * decodes it.
 */
function removeQueryPairs(input: {
	readonly search: string;
	readonly keys: ReadonlySet<string>;
}): string {
	const query = input.search.startsWith("?")
		? input.search.slice(1)
		: input.search;
	if (query === "") {
		return "";
	}
	return query
		.split("&")
		.filter((pair) => {
			// The leading `&` keeps a `?` at the start of the pair in its key.
			const key = new URLSearchParams(`&${pair}`).keys().next();
			return key.done === true || !input.keys.has(key.value);
		})
		.join("&");
}

const TRANSPORT_KEYS: ReadonlySet<string> = new Set([QUERY_KEYS.viewPayload]);

/** The URL without Vorma's transport query parameter (`vorma-json`). */
function stripTransportKeys(url: URL): URL {
	const stripped = new URL(url.href);
	stripped.search = removeQueryPairs({
		search: url.search,
		keys: TRANSPORT_KEYS,
	});
	return stripped;
}

/**
 * The page request's URL: the destination without its hash, with the build ID
 * key appended. A key of the same name in the destination is removed first.
 */
function buildPageRequestUrl(input: {
	readonly url: URL;
	readonly metadata: BootMetadata;
}): URL {
	const kept = removeQueryPairs({
		search: input.url.search,
		keys: TRANSPORT_KEYS,
	});
	const appended = `${encodeURIComponent(QUERY_KEYS.viewPayload)}=${encodeURIComponent(input.metadata.clientBuildId)}`;
	const requestUrl = new URL(input.url.href);
	requestUrl.hash = "";
	requestUrl.search = kept === "" ? appended : `${kept}&${appended}`;
	return requestUrl;
}

/**
 * Builds the page request for a destination, runs the application's request
 * preparation, sends it inside an isolated request `Scope`, and classifies the
 * response. The request never follows an HTTP redirect itself: a redirect that
 * Vorma did not make, such as an authentication proxy's, makes the read a
 * `document` read, so that a navigation loads the requested URL as a document
 * and the browser follows the redirect.
 */
export function readPage(
	ctx: ClientCtx,
	input: {
		readonly url: URL;
		readonly requestKind: Extract<
			RequestKind,
			"nav" | "prefetch" | "revalidation"
		>;
	},
): Effect.Effect<PageRead> {
	return Effect.scoped(
		Effect.gen(function* () {
			const metadata = getBootMetadata(ctx);
			const requestUrl = buildPageRequestUrl({
				url: input.url,
				metadata,
			});
			const built = Result.try(() => {
				return new Request(requestUrl, {
					headers: {
						[REQUEST_HEADERS.accept]: HTTP_PROTOCOL.mediaTypes.json,
						[REQUEST_HEADERS.clientAcceptsRedirect]:
							HTTP_PROTOCOL.headerFlagValue,
					},
					redirect: "manual",
				});
			});
			if (Result.isFailure(built)) {
				return { kind: "failure", cause: built.failure };
			}
			const sent = yield* sendPreparedRequest(ctx, {
				request: built.success,
				requestKind: input.requestKind,
				callId: undefined,
				redirect: "manual",
			});
			if (sent.kind !== "ok") {
				return { kind: "failure", cause: sent.cause };
			}
			const response = sent.response;
			if (response.type === "opaqueredirect") {
				return { kind: "document" };
			}
			const strippedRequestUrl = stripTransportKeys(requestUrl);
			const requestedHref = readDestination(strippedRequestUrl);
			const serverBuildId = response.headers.get(
				RESPONSE_HEADERS.clientBuildId,
			);
			if (response.headers.get(RESPONSE_HEADERS.buildSkew) !== null) {
				return {
					kind: "build-skew",
					skew: {
						clientBuildId: metadata.clientBuildId,
						serverBuildId: serverBuildId ?? undefined,
						requestedHref,
						requestKind: input.requestKind,
						status: response.status,
					},
				};
			}
			const redirect = readClientRedirect(response.headers);
			if (redirect.kind === "invalid") {
				return { kind: "failure", cause: redirect.error };
			}
			if (redirect.kind === "redirect") {
				// Resolve references against the destination without transport query keys.
				const baseUrl = Result.try(() => {
					const stripped = stripTransportKeys(
						new URL(response.url || requestUrl.href),
					);
					stripped.hash = "";
					return stripped;
				});
				return Result.isSuccess(baseUrl)
					? {
							kind: "redirect",
							location: redirect.location,
							baseUrl: baseUrl.success,
							status: redirect.status,
						}
					: { kind: "failure", cause: baseUrl.failure };
			}
			if (serverBuildId === null) {
				return { kind: "document" };
			}
			if (serverBuildId !== metadata.clientBuildId) {
				// The payload's module URLs belong to the other build's module graph.
				return {
					kind: "build-skew",
					skew: {
						clientBuildId: metadata.clientBuildId,
						serverBuildId,
						requestedHref,
						requestKind: input.requestKind,
						status: response.status,
					},
				};
			}
			const contentType =
				response.headers.get(RESPONSE_HEADERS.contentType) ?? "";
			const isJson =
				contentType.split(";", 1)[0]?.trim().toLowerCase() ===
				HTTP_PROTOCOL.mediaTypes.json;
			if (!response.ok && !isJson) {
				// The document request for the same URL shows the server's answer.
				return { kind: "document" };
			}
			if (!isJson) {
				return {
					kind: "failure",
					cause: new Error(
						`The page request answered with the content type ${JSON.stringify(contentType)}.`,
					),
				};
			}
			const body = yield* readResponseText(response);
			if (body.kind !== "ok") {
				return { kind: "failure", cause: body.cause };
			}
			const parsed = Result.try(() => JSON.parse(body.text) as unknown);
			if (Result.isFailure(parsed)) {
				return { kind: "failure", cause: parsed.failure };
			}
			const payload = readNavPayload(parsed.success);
			if (Result.isFailure(payload)) {
				return { kind: "failure", cause: payload.failure };
			}
			const failure = payload.success.failure;
			const isNotFoundPage =
				failure === undefined &&
				payload.success.routes.at(-1)?.pattern ===
					PATTERN_PROTOCOL.notFoundPattern;
			if (
				failure === undefined
					? isNotFoundPage
						? response.status !== 404
						: !response.ok
					: failure.status !== response.status
			) {
				return {
					kind: "failure",
					cause: new Error(
						"The page payload does not match the HTTP response status.",
					),
				};
			}
			return { kind: "payload", payload: payload.success };
		}),
	);
}
