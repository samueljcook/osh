import * as Result from "effect/Result";
import { COOKIE_PREFIX_DEV, COOKIE_PREFIX_HOST } from "../../../contract.ts";
import { getCookieValue } from "../../cookies/browser/index.ts";
import type { CookieError } from "../../cookies/headers/index.ts";
import { testUnprefixedCookieName } from "../../cookies/syntax.ts";
/** Reads the server-issued encrypted CSRF value without decrypting or percent decoding it.
 * Attach the returned value to the configured CSRF request header. The cookie
 * name must not start with `__Host-`, `__Dev-`, or `__Secure-` in any ASCII case.
 */
export function getCsrfToken(options: {
	readonly security: "https" | "loopback-http";
	readonly cookieName: string;
}): Result.Result<string | undefined, CookieError> {
	if (!testUnprefixedCookieName(options.cookieName)) {
		return Result.fail({ kind: "invalid-name" });
	}
	return getCookieValue({
		name: `${options.security === "https" ? COOKIE_PREFIX_HOST : COOKIE_PREFIX_DEV}${options.cookieName}`,
		encoding: "raw",
	});
}
