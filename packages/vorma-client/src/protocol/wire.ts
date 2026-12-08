import * as Result from "effect/Result";
import type {
	CompiledNestedPattern,
	PatternSegment,
} from "primitives-ts/path-matcher";
import type { RedirectStatus } from "./contract.ts";
import { HTTP_PROTOCOL } from "./contract.ts";
import type { SearchObjectShape, SearchShape } from "./search.ts";
import { readClientOnlySearchShape, readSearchShape } from "./search.ts";

/*
The payloads that the server writes, read from `JSON.parse` output. Every
reader checks the structure that the client relies on and returns an error for
a payload that is not the server's shape; a reader asserts a decoded type for
a value only after it has checked the value's structure. A field that the server
omits when it is empty is read as empty, as the server's omission rules define.
Wire JSON property names use camelCase.
*/

export type PayloadReadError = {
	readonly kind: "payload-read-error";
	readonly path: string;
	readonly expected: string;
};

export type HeadEl = {
	readonly tag: string;
	readonly attrs?: Readonly<Record<string, string>>;
	readonly html?: string;
};

/**
 * A raw HTML head item. Its key is 32 lowercase hexadecimal characters, which
 * the server computes; equal items have equal keys.
 */
export type HeadRawHtml = { readonly rawHtml: string; readonly key: string };

/** Whether the text is a 32-character lowercase hexadecimal key. */
export function checkHexKey32(text: string): boolean {
	return /^[0-9a-f]{32}$/.test(text);
}

/** Whether the text is a 128-character lowercase hexadecimal key. */
export function checkHexKey128(text: string): boolean {
	return /^[0-9a-f]{128}$/.test(text);
}

export type HeadItem = HeadEl | HeadRawHtml;

export type DocumentAttrs = {
	readonly html: Readonly<Record<string, string>>;
	readonly head: Readonly<Record<string, string>>;
	readonly body: Readonly<Record<string, string>>;
};

/** A failure that the server answered: its status and, when public, its declared error or rejection. */
export type ServerFailure =
	| {
			readonly kind: "declared-error";
			readonly status: number;
			readonly declaredError: unknown;
	  }
	| {
			readonly kind: "rejection";
			readonly status: number;
			readonly clientMsg: string;
	  }
	| { readonly kind: "undeclared-failure"; readonly status: number };

/** A page's server failure with the position of the first position that did not render. */
export type PageServerFailure = ServerFailure & {
	readonly positionIndex: number;
};

/** A field of a route record that the server writes or omits, so that a present `null` differs from an absent field. */
export type RouteRecordField =
	| { readonly kind: "absent" }
	| { readonly kind: "present"; readonly value: unknown };

export type RouteRecord = {
	readonly pattern: string;
	readonly params: Readonly<Record<string, string>>;
	readonly splatValues: ReadonlyArray<string>;
	/** Present only when the route's client view defines a `clientLoader`. */
	readonly compiledPattern: CompiledNestedPattern | undefined;
	readonly searchShape: SearchShape | undefined;
	/** The search that the server parsed for the position's loader; the server writes it for a position with a search shape. */
	readonly searchInput: RouteRecordField;
	/** Explicitly declared client-only search parameter shape that the browser may update locally without a server round trip. */
	readonly clientOnlySearchShape: SearchObjectShape | undefined;
	/** The view module; null for a view without a client definition. */
	readonly moduleUrl: string | null;
	/** The loader output; absent for a position without one, and present as `null` for a JSON null output. */
	readonly loaderOutput: RouteRecordField;
};

export type PagePayload = {
	readonly routes: ReadonlyArray<RouteRecord>;
	readonly failure: PageServerFailure | undefined;
};

export type NavPayload = PagePayload & {
	readonly head: ReadonlyArray<HeadItem>;
	readonly documentAttrs: DocumentAttrs;
	readonly modulePreloadUrls: ReadonlyArray<string>;
	readonly cssBundles: ReadonlyArray<string>;
};

export type BootstrapPayload = PagePayload & {
	readonly clientBuildId: string;
	readonly contractVersion: string | undefined;
	readonly destinationKey: string | undefined;
	readonly documentAttrs: DocumentAttrs;
	readonly devMode: boolean;
};

function failRead(input: {
	readonly path: string;
	readonly expected: string;
}): Result.Result<never, PayloadReadError> {
	return Result.fail({
		kind: "payload-read-error",
		path: input.path,
		expected: input.expected,
	});
}

type JsonRecord = Readonly<Record<string, unknown>>;

function readRecord(
	value: unknown,
	path: string,
): Result.Result<JsonRecord, PayloadReadError> {
	return typeof value === "object" && value !== null && !Array.isArray(value)
		? Result.succeed(value as JsonRecord)
		: failRead({ path, expected: "an object" });
}

function readStringRecord(
	value: unknown,
	path: string,
): Result.Result<Readonly<Record<string, string>>, PayloadReadError> {
	const record = readRecord(value, path);
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	for (const [name, entry] of Object.entries(record.success)) {
		if (typeof entry !== "string") {
			return failRead({ path: `${path}.${name}`, expected: "a string" });
		}
	}
	return Result.succeed(record.success as Readonly<Record<string, string>>);
}

function readStringArray(
	value: unknown,
	path: string,
): Result.Result<ReadonlyArray<string>, PayloadReadError> {
	if (!Array.isArray(value)) {
		return failRead({ path, expected: "an array" });
	}
	for (const [index, entry] of value.entries()) {
		if (typeof entry !== "string") {
			return failRead({
				path: `${path}[${index}]`,
				expected: "a string",
			});
		}
	}
	return Result.succeed(value as ReadonlyArray<string>);
}

function readOptionalStringArray(
	record: JsonRecord,
	name: string,
): Result.Result<ReadonlyArray<string>, PayloadReadError> {
	return record[name] === undefined
		? Result.succeed([])
		: readStringArray(record[name], `$.${name}`);
}

const REDIRECT_STATUSES: ReadonlyMap<string, RedirectStatus> = new Map(
	HTTP_PROTOCOL.redirectStatuses.map((status) => [String(status), status]),
);

/** Reads the redirect status header, which the server writes as the status's decimal digits. */
export function readRedirectStatus(
	value: string | null,
): Result.Result<RedirectStatus, PayloadReadError> {
	const status = value === null ? undefined : REDIRECT_STATUSES.get(value);
	return status === undefined
		? failRead({ path: "$", expected: "one of 302, 303, 307, or 308" })
		: Result.succeed(status);
}

/**
 * Reads the segments of a compiled pattern, in the order that the path matcher
 * requires: a splat or index segment only at the end, a static segment with a
 * value, and dynamic segments with distinct, nonempty param names.
 */
function readSegments(
	value: unknown,
	path: string,
): Result.Result<ReadonlyArray<PatternSegment>, PayloadReadError> {
	if (!Array.isArray(value)) {
		return failRead({ path, expected: "an array" });
	}
	const segments: Array<PatternSegment> = [];
	const paramNames = new Set<string>();
	for (const [index, entry] of value.entries()) {
		const segmentPath = `${path}[${index}]`;
		const previous = segments.at(-1);
		if (previous?.kind === "splat" || previous?.kind === "index") {
			return failRead({
				path: segmentPath,
				expected: "no segment after a splat or index segment",
			});
		}
		const record = readRecord(entry, segmentPath);
		if (Result.isFailure(record)) {
			return Result.fail(record.failure);
		}
		const kind = record.success["kind"];
		if (kind === "static") {
			const staticValue = record.success["value"];
			if (typeof staticValue !== "string" || staticValue === "") {
				return failRead({
					path: `${segmentPath}.value`,
					expected: "a nonempty string",
				});
			}
			segments.push({ kind, value: staticValue });
		} else if (kind === "dynamic") {
			const paramName = record.success["paramName"];
			if (
				typeof paramName !== "string" ||
				paramName === "" ||
				paramNames.has(paramName)
			) {
				return failRead({
					path: `${segmentPath}.paramName`,
					expected:
						"a nonempty string that no other segment of the pattern names",
				});
			}
			paramNames.add(paramName);
			segments.push({ kind, paramName });
		} else if (kind === "splat" || kind === "index") {
			segments.push({ kind });
		} else {
			return failRead({
				path: `${segmentPath}.kind`,
				expected: "a pattern segment kind",
			});
		}
	}
	return Result.succeed(segments);
}

function readRouteRecord(
	value: unknown,
	path: string,
): Result.Result<RouteRecord, PayloadReadError> {
	const record = readRecord(value, path);
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const fields = record.success;
	const pattern = fields["pattern"];
	if (typeof pattern !== "string") {
		return failRead({ path: `${path}.pattern`, expected: "a string" });
	}
	const params =
		fields["params"] === undefined
			? Result.succeed({} as Readonly<Record<string, string>>)
			: readStringRecord(fields["params"], `${path}.params`);
	if (Result.isFailure(params)) {
		return Result.fail(params.failure);
	}
	const splatValues =
		fields["splatValues"] === undefined
			? Result.succeed([] as ReadonlyArray<string>)
			: readStringArray(fields["splatValues"], `${path}.splatValues`);
	if (Result.isFailure(splatValues)) {
		return Result.fail(splatValues.failure);
	}
	let compiledPattern: CompiledNestedPattern | undefined;
	if (fields["compiledPattern"] !== undefined) {
		const compiled = readRecord(
			fields["compiledPattern"],
			`${path}.compiledPattern`,
		);
		if (Result.isFailure(compiled)) {
			return Result.fail(compiled.failure);
		}
		const compiledPatternText = compiled.success["pattern"];
		if (
			compiledPatternText !== undefined &&
			typeof compiledPatternText !== "string"
		) {
			return failRead({
				path: `${path}.compiledPattern.pattern`,
				expected: "a string",
			});
		}
		const segments = readSegments(
			compiled.success["segments"],
			`${path}.compiledPattern.segments`,
		);
		if (Result.isFailure(segments)) {
			return Result.fail(segments.failure);
		}
		compiledPattern = {
			kind: "nested",
			pattern: compiledPatternText ?? pattern,
			segments: segments.success,
		};
	}
	let searchShape: SearchShape | undefined;
	if (fields["searchShape"] !== undefined) {
		const shape = readSearchShape(
			fields["searchShape"],
			`${path}.searchShape`,
		);
		if (Result.isFailure(shape)) {
			return failRead({
				path: `${path}.searchShape`,
				expected: shape.failure,
			});
		}
		searchShape = shape.success;
	}
	const moduleUrl = fields["importUrl"];
	if (moduleUrl !== null && typeof moduleUrl !== "string") {
		return failRead({
			path: `${path}.importUrl`,
			expected: "a string or null",
		});
	}
	let clientOnlySearchShape: SearchObjectShape | undefined;
	if (fields["clientOnlySearchShape"] !== undefined) {
		const shape = readClientOnlySearchShape(
			fields["clientOnlySearchShape"],
			`${path}.clientOnlySearchShape`,
		);
		if (Result.isFailure(shape)) {
			return failRead({
				path: `${path}.clientOnlySearchShape`,
				expected: shape.failure,
			});
		}
		clientOnlySearchShape = shape.success;
	}
	return Result.succeed({
		pattern,
		params: params.success,
		splatValues: splatValues.success,
		compiledPattern,
		searchShape,
		searchInput: readRouteRecordField(fields, "searchInput"),
		clientOnlySearchShape,
		moduleUrl,
		loaderOutput: readRouteRecordField(fields, "loaderOutput"),
	});
}

function readRouteRecordField(
	fields: JsonRecord,
	name: string,
): RouteRecordField {
	return Object.hasOwn(fields, name)
		? { kind: "present", value: fields[name] }
		: { kind: "absent" };
}

function readFailureFields(
	fields: JsonRecord,
	path: string,
): Result.Result<ServerFailure, PayloadReadError> {
	const status = fields["status"];
	if (
		typeof status !== "number" ||
		!Number.isInteger(status) ||
		status < 400 ||
		status > 599
	) {
		return failRead({
			path: `${path}.status`,
			expected: "an HTTP failure status from 400 to 599",
		});
	}
	if (Object.hasOwn(fields, "declaredError")) {
		if (Object.hasOwn(fields, "rejection")) {
			return failRead({
				path,
				expected: "at most one public error variant",
			});
		}
		return Result.succeed({
			kind: "declared-error",
			status,
			declaredError: fields["declaredError"],
		});
	}
	if (Object.hasOwn(fields, "rejection")) {
		const rejection = readRecord(fields["rejection"], `${path}.rejection`);
		if (Result.isFailure(rejection)) {
			return Result.fail(rejection.failure);
		}
		const clientMsg = rejection.success["clientMsg"];
		if (typeof clientMsg !== "string") {
			return failRead({
				path: `${path}.rejection.clientMsg`,
				expected: "a string",
			});
		}
		return Result.succeed({ kind: "rejection", status, clientMsg });
	}
	return Result.succeed({ kind: "undeclared-failure", status });
}

function readPagePayload(
	fields: JsonRecord,
): Result.Result<PagePayload, PayloadReadError> {
	const rawRoutes = fields["routes"];
	if (!Array.isArray(rawRoutes)) {
		return failRead({ path: "$.routes", expected: "an array" });
	}
	const routes: Array<RouteRecord> = [];
	for (const [index, rawRoute] of rawRoutes.entries()) {
		const route = readRouteRecord(rawRoute, `$.routes[${index}]`);
		if (Result.isFailure(route)) {
			return Result.fail(route.failure);
		}
		routes.push(route.success);
	}
	let failure: PageServerFailure | undefined;
	if (fields["failure"] !== undefined) {
		const record = readRecord(fields["failure"], "$.failure");
		if (Result.isFailure(record)) {
			return Result.fail(record.failure);
		}
		// The failing position follows the positions that rendered, so its
		// index is at most the number of route records.
		const index = record.success["index"];
		if (
			typeof index !== "number" ||
			!Number.isInteger(index) ||
			index < 0 ||
			index > routes.length
		) {
			return failRead({
				path: "$.failure.index",
				expected: `an integer from 0 to ${routes.length}`,
			});
		}
		const read = readFailureFields(record.success, "$.failure");
		if (Result.isFailure(read)) {
			return Result.fail(read.failure);
		}
		failure = { ...read.success, positionIndex: index };
	}
	return Result.succeed({ routes, failure });
}

function readElement(
	value: unknown,
	path: string,
): Result.Result<HeadEl, PayloadReadError> {
	const record = readRecord(value, path);
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const tag = record.success["tag"];
	if (typeof tag !== "string") {
		return failRead({ path: `${path}.tag`, expected: "a string" });
	}
	const html = record.success["html"];
	if (html !== undefined && typeof html !== "string") {
		return failRead({ path: `${path}.html`, expected: "a string" });
	}
	const attrs =
		record.success["attrs"] === undefined
			? undefined
			: readStringRecord(record.success["attrs"], `${path}.attrs`);
	if (attrs !== undefined && Result.isFailure(attrs)) {
		return Result.fail(attrs.failure);
	}
	return Result.succeed({
		tag,
		...(attrs === undefined ? {} : { attrs: attrs.success }),
		...(html === undefined ? {} : { html }),
	});
}

function readHead(
	value: unknown,
): Result.Result<ReadonlyArray<HeadItem>, PayloadReadError> {
	if (!Array.isArray(value)) {
		return failRead({ path: "$.head", expected: "an array" });
	}
	const items: Array<HeadItem> = [];
	for (const [index, entry] of value.entries()) {
		const path = `$.head[${index}]`;
		if (typeof entry === "object" && entry !== null && "rawHtml" in entry) {
			if (typeof entry.rawHtml !== "string") {
				return failRead({
					path: `${path}.rawHtml`,
					expected: "a string",
				});
			}
			const key = "key" in entry ? entry.key : undefined;
			if (typeof key !== "string" || !checkHexKey32(key)) {
				return failRead({
					path: `${path}.key`,
					expected: "32 lowercase hexadecimal characters",
				});
			}
			items.push({ rawHtml: entry.rawHtml, key });
			continue;
		}
		const read = readElement(entry, path);
		if (Result.isFailure(read)) {
			return Result.fail(read.failure);
		}
		items.push(read.success);
	}
	return Result.succeed(items);
}

function readDocumentAttrs(
	value: unknown,
): Result.Result<DocumentAttrs, PayloadReadError> {
	if (value === undefined) {
		return Result.succeed({ html: {}, head: {}, body: {} });
	}
	const record = readRecord(value, "$.documentAttrs");
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const sections = {} as Record<
		"html" | "head" | "body",
		Readonly<Record<string, string>>
	>;
	for (const name of ["html", "head", "body"] as const) {
		const read =
			record.success[name] === undefined
				? Result.succeed({} as Readonly<Record<string, string>>)
				: readStringRecord(
						record.success[name],
						`$.documentAttrs.${name}`,
					);
		if (Result.isFailure(read)) {
			return Result.fail(read.failure);
		}
		sections[name] = read.success;
	}
	return Result.succeed(sections);
}

function checkVisibleAscii(value: unknown): value is string {
	return (
		typeof value === "string" && value.length > 0 && !/[^!-~]/.test(value)
	);
}

/** Reads a navigation payload. */
export function readNavPayload(
	raw: unknown,
): Result.Result<NavPayload, PayloadReadError> {
	const record = readRecord(raw, "$");
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const routePayload = readPagePayload(record.success);
	if (Result.isFailure(routePayload)) {
		return Result.fail(routePayload.failure);
	}
	const head = readHead(record.success["head"]);
	if (Result.isFailure(head)) {
		return Result.fail(head.failure);
	}
	const documentAttrs = readDocumentAttrs(record.success["documentAttrs"]);
	if (Result.isFailure(documentAttrs)) {
		return Result.fail(documentAttrs.failure);
	}
	const modulePreloadUrls = readOptionalStringArray(record.success, "deps");
	if (Result.isFailure(modulePreloadUrls)) {
		return Result.fail(modulePreloadUrls.failure);
	}
	const cssBundles = readOptionalStringArray(record.success, "cssBundles");
	if (Result.isFailure(cssBundles)) {
		return Result.fail(cssBundles.failure);
	}
	return Result.succeed({
		...routePayload.success,
		head: head.success,
		documentAttrs: documentAttrs.success,
		modulePreloadUrls: modulePreloadUrls.success,
		cssBundles: cssBundles.success,
	});
}

/** Reads the initial document's payload. */
export function readBootstrapPayload(
	raw: unknown,
): Result.Result<BootstrapPayload, PayloadReadError> {
	const record = readRecord(raw, "$");
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const routePayload = readPagePayload(record.success);
	if (Result.isFailure(routePayload)) {
		return Result.fail(routePayload.failure);
	}
	const clientBuildId = record.success["clientBuildId"];
	if (
		!checkVisibleAscii(clientBuildId) ||
		clientBuildId === HTTP_PROTOCOL.unnamedBuildQueryValue
	) {
		return failRead({
			path: "$.clientBuildId",
			expected: `a visible ASCII build identifier other than ${HTTP_PROTOCOL.unnamedBuildQueryValue}`,
		});
	}
	const contractVersion = record.success["contractVersion"];
	if (contractVersion !== undefined && typeof contractVersion !== "string") {
		return failRead({ path: "$.contractVersion", expected: "a string" });
	}
	const destinationKey = record.success["destinationKey"];
	if (
		destinationKey !== undefined &&
		(typeof destinationKey !== "string" || !checkHexKey128(destinationKey))
	) {
		return failRead({
			path: "$.destinationKey",
			expected: "a 128-character lowercase hexadecimal string",
		});
	}
	const documentAttrs = readDocumentAttrs(record.success["documentAttrs"]);
	if (Result.isFailure(documentAttrs)) {
		return Result.fail(documentAttrs.failure);
	}
	// The server writes `isDev` only for a development document.
	const isDev = record.success["isDev"];
	if (isDev !== undefined && typeof isDev !== "boolean") {
		return failRead({ path: "$.isDev", expected: "a boolean" });
	}
	return Result.succeed({
		...routePayload.success,
		clientBuildId,
		contractVersion,
		destinationKey,
		documentAttrs: documentAttrs.success,
		devMode: isDev === true,
	});
}

/** An endpoint's failure envelope: `{ failure: { status, declaredError | rejection } }`. */
export function readEndpointFailureEnvelope(
	raw: unknown,
): Result.Result<ServerFailure, PayloadReadError> {
	const record = readRecord(raw, "$");
	if (Result.isFailure(record)) {
		return Result.fail(record.failure);
	}
	const failure = readRecord(record.success["failure"], "$.failure");
	if (Result.isFailure(failure)) {
		return Result.fail(failure.failure);
	}
	return readFailureFields(failure.success, "$.failure");
}
