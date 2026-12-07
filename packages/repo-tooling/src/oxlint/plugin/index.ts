import { definePlugin } from "@oxlint/plugins";
import { PLUGIN_NAME } from "../../contract.ts";
import * as convertibleNamingConvention from "../rules/convertible-naming-convention.ts";
import * as noCommonBooleanFunctionPrefixes from "../rules/no-common-boolean-function-prefixes.ts";
import * as noComplexImplicitReturn from "../rules/no-complex-implicit-return.ts";

export { PLUGIN_NAME };

/** Oxlint plugin bundling the repository's custom naming and return-style rules. */
export default definePlugin({
	meta: { name: PLUGIN_NAME },
	rules: {
		[convertibleNamingConvention.RULE_NAME]:
			convertibleNamingConvention.rule,
		[noComplexImplicitReturn.RULE_NAME]: noComplexImplicitReturn.rule,
		[noCommonBooleanFunctionPrefixes.RULE_NAME]:
			noCommonBooleanFunctionPrefixes.rule,
	},
});
