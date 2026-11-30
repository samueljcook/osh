export const COOKIE_NAME_PATTERN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
export const COOKIE_VALUE_PATTERN =
	/^[\x21\x23-\x2b\x2d-\x3a\x3c-\x5b\x5d-\x7e]*$/;

/** Checks a caller-supplied name before a cookie policy adds its own prefix. */
export function testUnprefixedCookieName(name: string): boolean {
	return (
		COOKIE_NAME_PATTERN.test(name) &&
		!/^(?:__Host-|__Dev-|__Secure-)/i.test(name)
	);
}
